//! The render context (theme, culture, model formats), each visual's format and its data set:
//! the snapshot's evaluated rows, and nothing when there are none. Ported
//! from the live viewer (`crates/view/src/page.html`: `renderCtx`, `visFormat`, `dataset`,
//! `chartData`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use bicraft_locale::collation::{EquivalenceKey, TextIdentity, TextOrder};
use serde_json::Value;

use crate::canvas::Rgb;
use crate::cuts::MAX_ROWS;
use crate::fmt::{ColFmt, Locale, fmt_cell, fmt_parts, iso_serial, month_name};
use crate::fonts::FontBook;
use crate::places::Meaning;

pub const PT: f32 = 4.0 / 3.0;

/// The data colours of the snapshot's report theme `t` (`report.theme`), in series order: the
/// theme's own, else the classic palette for a report without a theme collection (as Desktop
/// draws it), else the default theme's.
pub(crate) fn palette(t: &Value) -> Vec<Rgb> {
    let colors: Vec<Rgb> = arr(get(t, "data_colors"))
        .iter()
        .take(64)
        .filter_map(Rgb::from_value)
        .collect();
    if !colors.is_empty() {
        colors
    } else if !t.is_object() {
        CLASSIC_COLORS.to_vec()
    } else {
        DEFAULT_COLORS.to_vec()
    }
}

pub const DEFAULT_COLORS: [Rgb; 20] = [
    Rgb(0x11, 0x8d, 0xff),
    Rgb(0x12, 0x23, 0x9e),
    Rgb(0xe6, 0x6c, 0x37),
    Rgb(0x6b, 0x00, 0x7b),
    Rgb(0xe0, 0x44, 0xa7),
    Rgb(0x74, 0x4e, 0xc2),
    Rgb(0xd9, 0xb3, 0x00),
    Rgb(0xd6, 0x45, 0x50),
    Rgb(0x19, 0x72, 0x78),
    Rgb(0x1a, 0xab, 0x40),
    Rgb(0x15, 0xc6, 0xf4),
    Rgb(0x40, 0x92, 0xff),
    Rgb(0xff, 0xa0, 0x58),
    Rgb(0xbe, 0x5d, 0xc9),
    Rgb(0xf4, 0x72, 0xd0),
    Rgb(0xb5, 0xa1, 0xff),
    Rgb(0xc4, 0xa2, 0x00),
    Rgb(0xff, 0x80, 0x80),
    Rgb(0x00, 0xdb, 0xbc),
    Rgb(0x5b, 0xd6, 0x67),
];
/// Title of a report without a theme (Desktop 2.158: light grey, regular, 9 pt = 12 px).
pub const CLASSIC_TITLE: Rgb = Rgb(0xc8, 0xc8, 0xc8);
pub const CLASSIC_TITLE_PX: f32 = 12.0;
/// Label size of a report without a theme: Desktop 2.158 draws axis labels, legends, table and
/// matrix cells and data labels at 8 pt (10.67 px; its DOM's computed styles).
pub const CLASSIC_LABEL_PT: f64 = 8.0;

/// A title's divider under a Fluent 2 base theme: Power BI Desktop 2.161.732.0 drew it 1 px,
/// #848484, across the visual's whole width inside its border (docs/dev/render.md "Titles, subtitles and dividers").
pub const FLUENT2_DIVIDER: Rgb = Rgb(0x84, 0x84, 0x84);
/// Desktop's palette for reports without a theme (Desktop 2.158).
pub const CLASSIC_COLORS: [Rgb; 20] = [
    Rgb(0x01, 0xb8, 0xaa),
    Rgb(0x37, 0x46, 0x49),
    Rgb(0xfd, 0x62, 0x5e),
    Rgb(0xf2, 0xc8, 0x0f),
    Rgb(0x5f, 0x6b, 0x6d),
    Rgb(0x8a, 0xd4, 0xeb),
    Rgb(0xfe, 0x96, 0x66),
    Rgb(0xa6, 0x69, 0x99),
    Rgb(0x35, 0x99, 0xb8),
    Rgb(0xdf, 0xbf, 0xbf),
    // Desktop 2.158 goes on with lighter variants (measured on 18-slice pies and treemaps)
    Rgb(0x4a, 0xc5, 0xbb),
    Rgb(0x5f, 0x6b, 0x6d),
    Rgb(0xfb, 0x82, 0x81),
    Rgb(0xf4, 0xd2, 0x5a),
    Rgb(0x7f, 0x89, 0x8a),
    Rgb(0xa4, 0xdd, 0xee),
    Rgb(0xfd, 0xab, 0x89),
    Rgb(0xb6, 0x87, 0xac),
    Rgb(0x28, 0x73, 0x8a),
    Rgb(0xa7, 0x8f, 0x8f),
];
/// Classic "good" colour (Desktop 2.158, report without a theme).
pub const CLASSIC_GOOD: Rgb = Rgb(0x3b, 0xb4, 0x4a);
pub const GOOD: Rgb = Rgb(0x1a, 0xab, 0x40);
pub const BAD: Rgb = Rgb(0xd6, 0x45, 0x54);

// --- JSON helpers --------------------------------------------------------------------------

pub fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    v.get(k).unwrap_or(&Value::Null)
}
pub fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
/// Text of a string, finite number or boolean (JS `str`).
pub fn st(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n
            .as_f64()
            .filter(|f| f.is_finite())
            .map(|f| {
                if f.fract() == 0.0 && f.abs() < 1e15 {
                    format!("{}", f as i64)
                } else {
                    format!("{f}")
                }
            })
            .unwrap_or_default(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}
pub fn sk<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
pub fn num(v: &Value, d: f64) -> f64 {
    v.as_f64().filter(|f| f.is_finite()).unwrap_or(d)
}
pub fn nk(v: &Value, k: &str, d: f64) -> f64 {
    num(get(v, k), d)
}
pub fn fin(v: &Value) -> Option<f64> {
    v.as_f64().filter(|f| f.is_finite())
}
/// The number a value is, an infinite one too ([`crate::fmt::infinite`]).
pub fn amount(v: &Value) -> Option<f64> {
    fin(v).or_else(|| crate::fmt::infinite(v))
}
pub fn clip(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        let mut t: String = s.chars().take(n.saturating_sub(1)).collect();
        t.push('…');
        t
    } else {
        s.to_string()
    }
}
pub fn clampf(v: f32, a: f32, b: f32) -> f32 {
    if v.is_nan() { a } else { v.max(a).min(b) }
}

/// What tells one value of a column from another ([`sel_key`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SelKey {
    Text(EquivalenceKey),
    Other(String),
}

/// The key of a value a slicer selects, a click marks or a colour is set for: texts are one value
/// as the model's language stores them (`same`: [`Ctx::identity`]), as the engine filters by
/// them.
pub fn sel_key(same: TextIdentity, x: &Value) -> SelKey {
    match x {
        Value::String(s) => SelKey::Text(same.key(s)),
        _ => SelKey::Other(key_of(x)),
    }
}
pub fn key_of(x: &Value) -> String {
    let mut key = String::new();
    put_key(&mut key, x);
    key
}

/// Writes [`key_of`] `x` at the end of `key`.
pub(crate) fn put_key(key: &mut String, x: &Value) {
    // (a text takes what is written)
    let _ = match x {
        Value::Null => write!(key, "null"),
        Value::String(s) => write!(key, "string:{s}"),
        // (a long whole number by its digits: two of them may share the nearest double)
        Value::Number(n) => match n.as_i64().filter(|n| n.unsigned_abs() > 1 << 53) {
            Some(n) => write!(key, "number:{n}"),
            None => write!(key, "number:{}", n.as_f64().unwrap_or(0.0)),
        },
        Value::Bool(b) => write!(key, "boolean:{b}"),
        other => write!(key, "object:{}", clip(&other.to_string(), 200)),
    };
}
/// Order of raw values: blanks first, numbers numerically, texts as the model's language lists
/// them (`lang`: [`Ctx::order`]).
pub fn cmp_raw(lang: TextOrder, a: &Value, b: &Value) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a.is_null(), b.is_null()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Less,
        (false, true) => return Ordering::Greater,
        _ => {}
    }
    if let (Some(x), Some(y)) = (a.as_i64(), b.as_i64()) {
        return x.cmp(&y);
    }
    if let (Some(x), Some(y)) = (amount(a), amount(b)) {
        return x.partial_cmp(&y).unwrap_or(Ordering::Equal);
    }
    lang.compare(&st(a), &st(b))
}

/// Orders two values of column `c`: by their model sort-by keys when the column has them (a
/// value without one after those with one), then as `cmp_raw`.
pub fn cmp_col(lang: TextOrder, c: Option<&Col>, a: &Value, b: &Value) -> std::cmp::Ordering {
    cmp_by(lang, c.and_then(|c| c.sort_keys.as_deref()), a, b)
}

/// A column's model sort-by keys: the key of each of its values ([`key_of`]).
pub type SortKeys = HashMap<String, Value>;

/// The `sort_keys` of a data column of the snapshot.
pub fn sort_keys_of(c: &Value) -> Option<SortKeys> {
    let pairs = arr(get(c, "sort_keys"));
    (!pairs.is_empty()).then(|| {
        pairs
            .iter()
            .take(MAX_ROWS)
            .filter_map(|p| Some((key_of(p.get(0)?), p.get(1)?.clone())))
            .collect()
    })
}

pub(crate) fn cmp_by(lang: TextOrder, keys: Option<&SortKeys>, a: &Value, b: &Value) -> std::cmp::Ordering {
    if let Some(keys) = keys {
        let o = match (keys.get(&key_of(a)), keys.get(&key_of(b))) {
            (Some(x), Some(y)) => cmp_raw(lang, x, y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
        if o.is_ne() {
            return o;
        }
    }
    cmp_raw(lang, a, b)
}

/// Writes the values `visual`'s selection and colours name (`slicer.selected`,
/// `interaction.selected.points`, `format.series_colors`) as its rows spell them: the page, which
/// cannot tell which texts the model's language takes for one value, then finds them by equality.
/// A value no row holds stays as it is.
fn mark_spellings(visual: &mut Value, same: TextIdentity) {
    // each value named: where it is and the data column it is of
    let mut named: Vec<(String, Option<usize>)> = Vec::new();
    let column = |v: &Value, k: &str| get(v, k).as_u64().and_then(|c| usize::try_from(c).ok());
    for i in 0..arr(get(get(visual, "slicer"), "selected")).len().min(1000) {
        named.push((format!("/slicer/selected/{i}"), Some(0)));
    }
    let points = arr(get(get(get(visual, "interaction"), "selected"), "points"));
    for (i, p) in points.iter().enumerate().take(1000) {
        for (j, e) in arr(p).iter().enumerate().take(16) {
            named.push((format!("/interaction/selected/points/{i}/{j}/v"), column(e, "c")));
        }
    }
    let colors = arr(get(get(visual, "format"), "series_colors"));
    for (i, c) in colors.iter().enumerate().take(5_000) {
        named.push((format!("/format/series_colors/{i}/value"), column(c, "column")));
    }
    let data = get(visual, "data");
    let rows = arr(get(data, "rows"));
    let at = |r: &Value, c: usize| r.get(c).and_then(Value::as_str).map(str::to_string);
    let mut spelled: HashMap<usize, (HashSet<String>, Option<HashMap<EquivalenceKey, String>>)> =
        HashMap::new();
    let mut changes: Vec<(String, String)> = Vec::new();
    for (path, column) in named {
        let (Some(c), Some(Value::String(x))) = (column, visual.pointer(&path)) else {
            continue;
        };
        let (texts, keyed) = spelled
            .entry(c)
            .or_insert_with(|| (rows.iter().filter_map(|r| at(r, c)).collect(), None));
        if texts.contains(x) {
            continue;
        }
        let keyed = keyed.get_or_insert_with(|| {
            let mut first = HashMap::new();
            for t in rows.iter().filter_map(|r| at(r, c)) {
                first.entry(same.key(&t)).or_insert(t);
            }
            first
        });
        if let Some(t) = keyed.get(&same.key(x)) {
            changes.push((path, t.clone()));
        }
    }
    for (path, t) in changes {
        if let Some(v) = visual.pointer_mut(&path) {
            *v = Value::String(t);
        }
    }
}

/// Tells the web page what it has no way to compute, the order and the identity of texts
/// ([`mark_orders`]'s fields, and the values a selection or a colour names written as the rows
/// spell them, docs/dev/viewer.md, "The older HTML page"). `culture`: the model's language.
pub fn mark_texts(visual: &mut Value, culture: Option<&str>) {
    mark_spellings(visual, TextIdentity::for_culture(culture));
    mark_orders(visual, culture.unwrap_or_default());
    mark_wholes(visual);
}

/// Most long whole numbers of a list of rows written for the web page.
const MAX_WHOLES: usize = 100_000;

/// Tells the web page the digits of the long whole numbers of a table or a matrix, which a browser
/// reads as doubles: `data.wholes` (`[row, column, digits]`, of the total row `null` for its row), and
/// `wholes` of each entry of `data.subtotals`.
fn mark_wholes(visual: &mut Value) {
    if !matches!(sk(visual, "type"), "tableEx" | "pivotTable") {
        return;
    }
    let of_row = |at: Value, row: &Value| -> Vec<Value> {
        arr(row)
            .iter()
            .enumerate()
            .filter_map(|(c, x)| {
                let n = x
                    .as_i64()
                    .filter(|n| n.unsigned_abs() >= crate::fmt::LONG_WHOLE)?;
                Some(serde_json::json!([at, c, n.to_string()]))
            })
            .collect()
    };
    let of_rows = |rows: &Value| -> Vec<Value> {
        let rows = arr(rows).iter().enumerate();
        rows.flat_map(|(r, row)| of_row(Value::from(r), row))
            .take(MAX_WHOLES)
            .collect()
    };
    let Some(d) = visual.get_mut("data").and_then(Value::as_object_mut) else {
        return;
    };
    let mut all = d.get("rows").map(of_rows).unwrap_or_default();
    all.extend(d.get("totals").into_iter().flat_map(|t| of_row(Value::Null, t)));
    if !all.is_empty() {
        d.insert("wholes".into(), Value::Array(all));
    }
    for l in d
        .get_mut("subtotals")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let all = of_rows(get(l, "data"));
        if let Some(l) = l.as_object_mut().filter(|_| !all.is_empty()) {
            l.insert("wholes".into(), Value::Array(all));
        }
    }
}

/// Tells the web page the order this renderer lists a visual's values in, which a browser has no
/// way to compute (docs/dev/viewer.md, "The older HTML page"): `data.columns[].order` on the grouping columns of
/// texts
/// (dates aside) or with a sort-by column, `"rows"` when the rows come in the order of the values,
/// else the first row of each value in that order; and
/// `slicer.missing`, the selected values no row holds, in order, each with how many of the rows'
/// values come before it. `culture`: the model's language.
fn mark_orders(visual: &mut Value, culture: &str) {
    let lang = TextOrder::for_culture(Some(culture));
    // (these list their rows as they come)
    let by_rows = matches!(sk(visual, "type"), "tableEx" | "multiRowCard");
    let slicer = !arr(get(get(visual, "slicer"), "selected")).is_empty();
    let data = get(visual, "data");
    let rows = arr(get(data, "rows"));
    if rows.is_empty() || (by_rows && !slicer) {
        return;
    }
    let mut orders: Vec<(usize, Value)> = Vec::new();
    let mut missing: Vec<Value> = Vec::new();
    for (i, c) in arr(get(data, "columns")).iter().enumerate() {
        if sk(c, "kind") != "column" {
            continue;
        }
        let at = |r: usize| rows.get(r).and_then(|r| r.get(i)).unwrap_or(&Value::Null);
        let mut seen = std::collections::HashSet::new();
        let mut firsts: Vec<usize> = (0..rows.len()).filter(|r| seen.insert(key_of(at(*r)))).collect();
        let keys = sort_keys_of(c);
        let cmp = |a: &Value, b: &Value| cmp_by(lang, keys.as_ref(), a, b);
        let sorted = firsts.is_sorted_by(|a, b| cmp(at(*a), at(*b)).is_le());
        if !sorted {
            firsts.sort_by(|a, b| cmp(at(*a), at(*b)));
        }
        if i == 0 && slicer {
            let mut absent: Vec<&Value> = arr(get(get(visual, "slicer"), "selected"))
                .iter()
                .take(1000)
                .filter(|x| !seen.contains(&key_of(x)))
                .collect();
            absent.sort_by(|a, b| cmp(a, b));
            missing = absent
                .into_iter()
                .map(|x| serde_json::json!([x, firsts.partition_point(|r| cmp(at(*r), x).is_lt())]))
                .collect();
        }
        let texts = sk(c, "data_type") != "dateTime" && firsts.iter().any(|r| at(*r).is_string());
        if !by_rows && firsts.len() > 1 && (texts || keys.is_some()) {
            orders.push((
                i,
                if sorted {
                    Value::from("rows")
                } else {
                    serde_json::json!(firsts)
                },
            ));
        }
    }
    for (i, order) in orders {
        if let Some(c) = visual
            .pointer_mut(&format!("/data/columns/{i}"))
            .and_then(Value::as_object_mut)
        {
            c.insert("order".into(), order);
        }
    }
    if !missing.is_empty()
        && let Some(s) = visual.get_mut("slicer").and_then(Value::as_object_mut)
    {
        s.insert("missing".into(), Value::Array(missing));
    }
}

// --- context -------------------------------------------------------------------------------

/// Theme, culture and model formats, resolved once per render.
pub struct Ctx<'a> {
    pub fonts: &'a FontBook,
    /// The images the snapshot names.
    pub assets: Option<&'a dyn crate::Assets>,
    pub colors: Vec<Rgb>,
    pub bg: Rgb,
    pub fg: Rgb,
    pub fg2: Rgb,
    pub muted: Rgb,
    pub faint: Rgb,
    pub grid: Rgb,
    pub track: Rgb,
    pub band: Rgb,
    /// A chart's category scroll bar: its track and its thumb (Desktop 2.158), and the darker
    /// thumb of a column chart whose axes are both hidden (Desktop 2.160.1151.0, about #707070).
    pub scroll_track: Rgb,
    pub scroll_thumb: Rgb,
    pub scroll_thumb_bare: Rgb,
    /// The scroll bar of a waterfall's steps under Fluent 2: its track and thumb, drawn at the
    /// opacities of `axes::stepped_scroll_bar` (Desktop 2.161.732.0: #E1E1E1 at 50 %, black at
    /// 24 %).
    pub step_scroll_track: Rgb,
    pub step_scroll_thumb: Rgb,
    pub accent: Rgb,
    pub font: String,
    /// The font of the texts of a chart being measured or drawn, other than `font` ([`Ctx::in_font`]).
    style: RefCell<Option<FontSpec>>,
    /// Label font size (px).
    pub px: f32,
    /// Chart text size (px): axis labels, legends, data labels. Desktop 2.158 draws them at 9 pt
    /// whatever the theme's `textClasses.label` or `visualStyles` font sizes say (observed with
    /// 10.5 pt in both, docs/dev/render.md, "The value axis"); 8 pt in the classic look. A visual's own font sizes win.
    pub chart_px: f32,
    /// Text box font size (px).
    pub text_px: f32,
    pub loc: Locale,
    /// The order of texts in the model's language (whatever culture the numbers are drawn in).
    pub order: TextOrder,
    /// Which texts are one value in the model's language.
    pub identity: TextIdentity,
    fmts: HashMap<(String, String), String>,
    fmts_by_name: HashMap<String, String>,
    types: HashMap<(String, String), String>,
    /// Column format strings (`Long Date`, `#,0.00`): a column field and its implicit measures
    /// (other than the counts) display with them, as in Desktop.
    col_fmts: HashMap<(String, String), String>,
    /// The measures and columns with the Image URL data category: their values are images.
    images: HashSet<(String, String)>,
    /// What the columns with a geographic data category name (a map's locations).
    places: HashMap<(String, String), Meaning>,
    /// The report's pages, for page navigators.
    pub pages: Vec<NavPage>,
    /// The report's bookmarks in their order (the snapshot's `bookmarks`), for bookmark
    /// navigators.
    pub bookmarks: Vec<NavBookmark>,
    /// The bookmark the reader applied last (`interaction.bookmark`), empty when none.
    pub bookmark: String,
    /// No theme: Desktop's classic look (light grey regular titles).
    pub classic: bool,
    /// A Fluent 2 base theme (`theme.fluent2`): tables and list slicers take the geometry Power BI
    /// Desktop 2.160.1233.0 drew for it (docs/dev/render.md, "The Fluent 2 look").
    pub fluent2: bool,
    /// The theme's `title` text class (`font_face`, `font_size` pt, `color`): visual titles
    /// that set none of these take them.
    pub title_class: Value,
    /// The structural colour classes the report's theme files set (`theme.color_classes`): the
    /// texts and grids Microsoft Learn ties to a class take it before a look's own colours
    /// (docs/dev/render.md, "Theme colour classes").
    pub classes: Classes,
    /// The snapshot's UI phrases (`ui.strings`: blank, total, and, all…), in Desktop's UI
    /// language (M10.2).
    strings: Value,
    /// The language of those phrases (`ui.strings_language`, e.g. `fr`), empty when absent.
    pub ui_lang: String,
    /// That of BIcraft's own visuals, with the culture of the report's numbers when they keep it
    /// (`ui.numbers`, [`crate::visual_words::reader_lang`]).
    pub own_lang: String,
    /// The reader's own language tag (`ui.language`, e.g. `ar-SA`), whose phrases may fall back to
    /// English: a visual that reads as its reader's language is written follows it.
    pub locale: String,
    /// The hit map being recorded (`RenderOptions::hits`) and the visual being drawn.
    pub ix: crate::hits::Ix,
    /// Where the reader's pointer is (`RenderOptions::pointer`): the button, shape or navigator
    /// button drawn in its hover or press state.
    pub pointer: Option<crate::states::Pointer>,
    /// Says a sentence of the engine's in a language (`RenderOptions::engine_words`).
    pub engine_words: Option<fn(&str, &str) -> String>,
    /// The reader's view of each Gantt, by visual name (`RenderOptions::gantt`).
    pub gantt: HashMap<String, crate::gantt::View>,
    /// The first item the reader scrolled each visual to, by visual name
    /// (`RenderOptions::scroll`).
    pub scroll: HashMap<String, usize>,
    /// The room the ground and the title leave a visual of ours with a zone set (`crate::zones`).
    pub(crate) area: std::cell::Cell<Option<[f64; 4]>>,
    /// The image under the plot of the visual being drawn ([`crate::plot_ground`]).
    pub(crate) plot_image: std::cell::RefCell<Option<std::sync::Arc<crate::imgs::Image>>>,
    /// The visuals whose zones are told ([`crate::PageImage::zones`]).
    pub(crate) zones_of: Vec<String>,
    /// Its layouts are run by zones though none is set, to tell where they are.
    pub(crate) probe: std::cell::Cell<bool>,
    /// An organization chart's tree is drawn whole (`RenderOptions::whole_trees`).
    pub whole_trees: bool,
    /// The visuals whose rows past those given the app reads as the reader scrolls
    /// (`RenderOptions::read_further`).
    pub read_further: std::collections::HashSet<String>,
    /// Not drawn again as the reader scrolls (`RenderOptions::still`).
    pub still: bool,
    /// The report is drawn in a visual identity (`crate::identity`).
    pub styled: bool,
    /// The visuals whose rows past those given cannot be read, with why (`RenderOptions::unread`).
    pub unread: HashMap<String, String>,
    /// The reader's today, a serial day (`RenderOptions::today`).
    pub today: Option<f64>,
    /// The theme's `good` and `bad` sentiment colours (`theme.good`, `theme.bad`), when it sets
    /// them.
    theme_good: Option<Rgb>,
    theme_bad: Option<Rgb>,
}

/// The structural colour classes a report's theme files set; `None` for a class none sets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Classes {
    /// `foreground`: titles, table and card values, slicer headers.
    pub fg: Option<Rgb>,
    /// `foregroundNeutralSecondary`: axis and legend labels, slicer items.
    pub secondary: Option<Rgb>,
    /// `foregroundNeutralTertiary`: card category labels.
    pub tertiary: Option<Rgb>,
    /// `backgroundLight`: gridlines and table grids.
    pub light: Option<Rgb>,
}

impl Classes {
    fn new(v: &Value) -> Classes {
        let c = |k: &str| Rgb::from_value(get(v, k));
        Classes {
            fg: c("foreground"),
            secondary: c("foreground_neutral_secondary"),
            tertiary: c("foreground_neutral_tertiary"),
            light: c("background_light"),
        }
    }

    /// A card's category labels: `foregroundNeutralTertiary`, else (BIcraft's choice) the
    /// secondary class.
    pub fn category(&self) -> Option<Rgb> {
        self.tertiary.or(self.secondary)
    }
}

/// A page as a page navigator lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct NavPage {
    pub name: String,
    pub label: String,
    /// Hidden in view mode.
    pub hidden: bool,
    /// A tooltip page.
    pub tooltip: bool,
}

/// A bookmark as a bookmark navigator lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct NavBookmark {
    pub name: String,
    pub label: String,
    /// Its group's display name and name, empty when it has none.
    pub group: String,
    pub group_name: String,
    /// The page it shows, empty when it names none.
    pub page: String,
}

/// The display name of a page or bookmark of the snapshot, else its name.
fn label_of(x: &Value) -> &str {
    if sk(x, "display_name").is_empty() {
        sk(x, "name")
    } else {
        sk(x, "display_name")
    }
}

/// A font family list, sanitized like the viewer's `safeFont` (names only, at most 4), with
/// Segoe UI behind.
pub fn safe_font(v: &str) -> String {
    let mut names: Vec<String> = v
        .split(',')
        .map(|s| {
            s.chars()
                .filter(|c| c.is_ascii_alphanumeric() || " _-".contains(*c))
                .collect::<String>()
        })
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(4)
        .collect();
    names.push("Segoe UI".into());
    names.join(", ")
}

impl<'a> Ctx<'a> {
    /// `draw`, the texts of a chart ([`crate::charts::font`]) in the font `of` sets.
    pub(crate) fn in_font<T>(&self, of: &FontSpec, draw: impl FnOnce() -> T) -> T {
        if of.family.is_none() && of.weight.is_none() && !of.italic {
            return draw();
        }
        let before = self.style.replace(Some(of.clone()));
        let out = draw();
        self.style.replace(before);
        out
    }

    /// The font of a chart's text at `px`.
    pub(crate) fn chart_font(&self, px: f32) -> crate::fonts::Font {
        let style = self.style.borrow();
        let Some(of) = style.as_ref() else {
            return crate::fonts::Font::new(&self.font, px);
        };
        crate::fonts::Font::new(of.family.as_deref().unwrap_or(&self.font), px)
            .weight(of.weight.unwrap_or(400))
            .italic(of.italic)
    }

    /// The first item the reader scrolled the visual being drawn to (`RenderOptions::scroll`;
    /// 0 when not scrolled).
    /// A small-multiple panel is not scrolled: the grid takes the visual's position.
    pub fn scrolled_to(&self) -> usize {
        if self.ix.in_panel() {
            return 0;
        }
        self.scroll.get(&self.ix.page_visual().1).copied().unwrap_or(0)
    }

    /// The first entry the reader scrolled the legend of the chart being drawn to
    /// (`RenderOptions::scroll` under [`crate::hits::legend_key`]; 0 when not scrolled).
    pub fn scrolled_legend(&self) -> usize {
        let key = crate::hits::legend_key(&self.ix.page_visual().1);
        self.scroll.get(&key).copied().unwrap_or(0)
    }

    /// Whether the app reads the rows of the visual being drawn past those given
    /// (`RenderOptions::read_further`, #35).
    pub fn reads_further(&self) -> bool {
        self.read_further.contains(&self.ix.page_visual().1)
    }

    /// Why the rows of the visual being drawn past those given cannot be read, when they cannot
    /// (`RenderOptions::unread`).
    pub fn unread_of(&self) -> Option<&str> {
        self.unread.get(&self.ix.page_visual().1).map(String::as_str)
    }

    /// The first column the reader scrolled the grid being drawn to sideways
    /// (`RenderOptions::scroll` under [`crate::hits::across_key`]; 0 when not scrolled).
    pub fn scrolled_across(&self) -> usize {
        let key = crate::hits::across_key(&self.ix.page_visual().1);
        self.scroll.get(&key).copied().unwrap_or(0)
    }

    /// `culture`: the formatting culture (numbers, dates, automatic titles); `None` is the
    /// snapshot's model culture (Desktop formats in it, whatever the translation shown), en-US
    /// when absent. The single place where a culture enters the renderer (localisation: M10).
    pub fn new(snap: &Value, fonts: &'a FontBook, culture: Option<&str>) -> Ctx<'a> {
        let report = get(snap, "report");
        let t = get(report, "theme");
        let model = get(snap, "model");
        fonts.set_language(get(model, "culture").as_str().unwrap_or(""));
        let colors = palette(t);
        // a report without a theme collection: Desktop draws it with the classic palette; a
        // custom theme without a base theme (`classic`) keeps the classic look under its colours
        let classic = !t.is_object() || get(t, "classic").as_bool() == Some(true);
        let bg = Rgb::from_value(get(t, "background")).unwrap_or(Rgb::WHITE);
        let fg = Rgb::from_value(get(t, "foreground")).unwrap_or(Rgb(0x25, 0x24, 0x23));
        let default = fg == Rgb(0x25, 0x24, 0x23) && bg == Rgb::WHITE;
        let mut fmts = HashMap::new();
        let mut fmts_by_name = HashMap::new();
        let mut types = HashMap::new();
        let mut col_fmts = HashMap::new();
        let mut images = HashSet::new();
        let mut places = HashMap::new();
        let image_url = |v: &Value| sk(v, "data_category").eq_ignore_ascii_case("ImageUrl");
        let mut n = 0usize;
        'outer: for tb in arr(get(model, "tables")) {
            let tn = sk(tb, "name").to_string();
            for m in arr(get(tb, "measures")) {
                n += 1;
                if n > 60_000 {
                    break 'outer;
                }
                let (mn, f) = (sk(m, "name"), sk(m, "format_string"));
                if image_url(m) {
                    images.insert((tn.clone(), mn.to_string()));
                }
                if mn.is_empty() || f.is_empty() {
                    continue;
                }
                fmts.insert((tn.clone(), mn.to_string()), f.to_string());
                fmts_by_name
                    .entry(mn.to_string())
                    .or_insert_with(|| f.to_string());
            }
            for c in arr(get(tb, "columns")) {
                n += 1;
                if n > 60_000 {
                    break 'outer;
                }
                if image_url(c) {
                    images.insert((tn.clone(), sk(c, "name").to_string()));
                }
                let place = Meaning::of(sk(c, "data_category"));
                if place != Meaning::Any {
                    places.insert((tn.clone(), sk(c, "name").to_string()), place);
                }
                types.insert(
                    (tn.clone(), sk(c, "name").to_string()),
                    sk(c, "data_type").to_string(),
                );
                if !sk(c, "format_string").is_empty() {
                    col_fmts.insert(
                        (tn.clone(), sk(c, "name").to_string()),
                        clip(sk(c, "format_string"), 200),
                    );
                }
            }
            // a hierarchy's level shown under its own name holds its column's texts
            for l in arr(get(tb, "hierarchy_levels"))
                .iter()
                .flat_map(|h| arr(get(h, "levels")))
                .take(1000)
            {
                let (level, column) = (sk(l, "name"), sk(l, "column"));
                let named = |n: &str| (tn.clone(), n.to_string());
                if !types.contains_key(&named(level))
                    && let Some(p) = places.get(&named(column)).copied()
                {
                    places.insert(named(level), p);
                }
            }
        }
        let pages = arr(get(report, "pages"))
            .iter()
            .filter(|p| p.is_object())
            .take(100)
            .map(|p| NavPage {
                name: clip(sk(p, "name"), 200),
                label: clip(label_of(p), 60),
                hidden: get(p, "hidden") == &Value::Bool(true),
                tooltip: sk(p, "page_type") == "tooltip",
            })
            .collect();
        let bookmarks = arr(get(get(snap, "bookmarks"), "bookmarks"))
            .iter()
            .filter(|b| !sk(b, "name").is_empty())
            .take(200)
            .map(|b| NavBookmark {
                name: clip(sk(b, "name"), 200),
                label: clip(label_of(b), 60),
                group: clip(sk(b, "group"), 200),
                group_name: clip(sk(b, "group_name"), 200),
                page: sk(b, "page").to_string(),
            })
            .collect();
        let bookmark = clip(sk(get(snap, "interaction"), "bookmark"), 200);
        let formats = culture
            .or_else(|| get(model, "culture").as_str())
            .unwrap_or("en-US");
        let ui = get(snap, "ui");
        let own_lang = match sk(ui, "numbers") {
            "report" => crate::visual_words::reader_lang(sk(ui, "strings_language"), formats),
            _ => sk(ui, "strings_language").chars().take(20).collect(),
        };
        let classes = Classes::new(get(t, "color_classes"));
        let dark = bg.lum() < 0.18;
        let accent = Rgb::from_value(get(t, "table_accent"))
            .unwrap_or(colors.first().copied().unwrap_or(DEFAULT_COLORS[0]));
        Ctx {
            fonts,
            assets: None,
            ix: crate::hits::Ix::default(),
            pointer: None,
            engine_words: None,
            gantt: HashMap::new(),
            scroll: HashMap::new(),
            area: std::cell::Cell::new(None),
            plot_image: std::cell::RefCell::new(None),
            zones_of: Vec::new(),
            probe: std::cell::Cell::new(false),
            whole_trees: false,
            read_further: std::collections::HashSet::new(),
            still: false,
            styled: false,
            unread: HashMap::new(),
            today: None,
            theme_good: Rgb::from_value(get(t, "good")),
            theme_bad: Rgb::from_value(get(t, "bad")),
            bg,
            fg,
            classic,
            fluent2: get(t, "fluent2").as_bool() == Some(true),
            title_class: get(get(t, "text_classes"), "title").clone(),
            classes,
            strings: get(get(snap, "ui"), "strings").clone(),
            ui_lang: sk(get(snap, "ui"), "strings_language").chars().take(20).collect(),
            own_lang,
            locale: sk(get(snap, "ui"), "language").chars().take(40).collect(),
            fg2: if default {
                Rgb(0x60, 0x5e, 0x5c)
            } else {
                fg.mix(bg, 0.2)
            },
            muted: classes.secondary.unwrap_or(if classic {
                Rgb(0x77, 0x77, 0x77)
            } else if default {
                Rgb(0x60, 0x5e, 0x5c)
            } else {
                fg.mix(bg, 0.3)
            }),
            faint: fg.mix(bg, 0.65),
            grid: classes.light.unwrap_or(if classic {
                Rgb(0xea, 0xea, 0xea)
            } else {
                fg.mix(bg, 0.92)
            }),
            track: fg.mix(bg, 0.88),
            band: fg.mix(bg, 0.93),
            // (over a dark ground, its greys: a light track would be the brightest thing of the chart)
            scroll_track: if dark {
                fg.mix(bg, 0.88)
            } else {
                Rgb(0xf4, 0xf4, 0xf4)
            },
            scroll_thumb: if dark {
                fg.mix(bg, 0.4)
            } else {
                Rgb(0xc4, 0xc4, 0xc4)
            },
            scroll_thumb_bare: if dark {
                fg.mix(bg, 0.3)
            } else {
                Rgb(0x70, 0x70, 0x70)
            },
            step_scroll_track: if dark {
                fg.mix(bg, 0.7)
            } else {
                Rgb(0xe1, 0xe1, 0xe1)
            },
            step_scroll_thumb: if dark { fg } else { Rgb(0, 0, 0) },
            accent,
            colors,
            font: safe_font(sk(t, "font_family")),
            style: RefCell::new(None),
            px: clampf(
                nk(t, "font_size", if classic { CLASSIC_LABEL_PT } else { 9.0 }) as f32,
                6.0,
                24.0,
            ) * PT,
            text_px: clampf(nk(t, "font_size", 10.0) as f32, 6.0, 40.0) * PT,
            chart_px: if classic { CLASSIC_LABEL_PT as f32 } else { 9.0 } * PT,
            loc: Locale {
                infinity: match sk(get(get(snap, "ui"), "strings"), "infinity") {
                    "" => "Infinity".into(),
                    t => clip(t, 40),
                },
                ..Locale::new(formats)
            },
            order: TextOrder::for_culture(get(model, "culture").as_str()),
            identity: TextIdentity::for_culture(get(model, "culture").as_str()),
            fmts,
            fmts_by_name,
            types,
            col_fmts,
            images,
            places,
            pages,
            bookmarks,
            bookmark,
        }
    }

    /// A UI phrase from the snapshot (`ui.strings`), else the English one.
    pub fn t(&self, key: &str, default: &str) -> String {
        match self.strings.get(key).and_then(Value::as_str) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => default.to_string(),
        }
    }

    /// "(Blank)" in the UI language.
    pub fn blank(&self) -> String {
        self.t("blank", BLANK)
    }

    /// An aggregation's name for a field ("Sum of Amount"), from `ui.strings.aggregations`.
    pub fn agg_name(&self, func: &str, field: &str) -> Option<String> {
        let key = func.to_lowercase();
        if let Some(t) = self
            .strings
            .get("aggregations")
            .and_then(|a| a.get(key.as_str()))
            .and_then(Value::as_str)
        {
            return Some(t.replace("{0}", field));
        }
        agg_prefix(func).map(|p| format!("{p}{field}"))
    }

    /// A colour Desktop's classic look fixes (`fixed`), unless the theme sets the colour class
    /// that colours it (`class`); a themed look's colour (`themed`) otherwise.
    pub fn classic_ink(&self, class: Option<Rgb>, fixed: Rgb, themed: Rgb) -> Rgb {
        if self.classic {
            class.unwrap_or(fixed)
        } else {
            themed
        }
    }

    /// The "good" sentiment colour (KPI met, waterfall increase): the theme's `good`, else
    /// Desktop's default. Power BI Desktop 2.161.732.0 drew a KPI's met value and a waterfall's
    /// increases in the theme's `good`, its decreases in its `bad` (docs/dev/render.md, "The Fluent 2 look").
    pub fn good(&self) -> Rgb {
        self.theme_good
            .unwrap_or(if self.classic { CLASSIC_GOOD } else { GOOD })
    }

    /// The "bad" sentiment colour (KPI missed, waterfall decrease): the theme's `bad`, else
    /// `classic` (the classic KPI's red) or Desktop's default.
    pub fn bad(&self, classic: Rgb) -> Rgb {
        self.theme_bad.unwrap_or(if self.classic { classic } else { BAD })
    }

    pub fn color(&self, i: usize) -> Rgb {
        self.colors
            .get(i % self.colors.len().max(1))
            .copied()
            .unwrap_or(DEFAULT_COLORS[0])
    }

    /// Fluent 2's secondary text (`foregroundNeutralSecondary`): the class a theme file sets,
    /// else the #616161 Power BI Desktop 2.161.732.0 drew for new-card labels and pie labels.
    pub fn fluent2_secondary(&self) -> Rgb {
        self.classes.secondary.unwrap_or(Rgb(0x61, 0x61, 0x61))
    }
}

// --- columns ---------------------------------------------------------------------------------

/// The role class of a data role name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rc {
    Cat,
    Col,
    Leg,
    Tip,
    Y2,
    Goal,
    Min,
    Max,
    Val,
    None,
}

pub fn role_class(role: &str) -> Rc {
    let r: String = role
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_')
        .collect();
    match r.as_str() {
        "category" | "axis" | "row" | "rows" | "group" | "details" | "location" | "trendline" | "xaxis" => {
            Rc::Cat
        }
        "columns" | "column" => Rc::Col,
        "legend" | "series" => Rc::Leg,
        "tooltips" | "tooltip" => Rc::Tip,
        "y2" | "linevalues" | "secondaryy" => Rc::Y2,
        "goal" | "goals" | "target" | "targetvalue" => Rc::Goal,
        "minvalue" | "min" => Rc::Min,
        "maxvalue" | "max" => Rc::Max,
        "y" | "value" | "values" | "size" | "indicator" | "data" | "measure" | "measures" | "field"
        | "fields" => Rc::Val,
        _ => Rc::None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Col {
    pub name: String,
    pub role: String,
    pub rc: Rc,
    pub kind: String,
    pub typ: String,
    /// Its format: the measure's static one, or, when its values have their own ([`Col::own`]), what
    /// a value drawn without its cell (an axis' tick) takes.
    pub fmt: String,
    /// Set by [`settle_formats`] when its values have formats of their own.
    pub own: Option<OwnFmts>,
    pub func: String,
    /// The column an implicit aggregation reads ("Pct" of "Sum of Pct"), unless the report renames it.
    pub bare: Option<String>,
    /// A sparkline column's look (its cells are drawn as small charts).
    pub spark: Option<SparkStyle>,
    /// A grouping column ordered by a model sort-by column: each value's sort key (by
    /// `key_of`), from the engine's `sort_keys`.
    pub sort_keys: Option<std::sync::Arc<HashMap<String, Value>>>,
    /// An Image URL measure or column: its cells draw the image their URL holds.
    pub image: bool,
    /// What its texts name, from the column's data category.
    pub place: Meaning,
    /// The levels of totals that were not computed and that its rows do not add up to, as
    /// [`Level`] counts them; (0, 0) is the grand total (`total_missing`).
    pub untotalled: Vec<(usize, usize)>,
    /// Whether its rows were seen not to add up to its total (`not_adding`): a visual that adds them says so.
    pub not_adding: bool,
    /// Whether it is the secondary axis' value that the legend of a line chart splits, having no other
    /// ([`second_axis_alone`]).
    pub second_axis: bool,
}

/// The formats of a column whose values have their own ([`CellFormats`]).
#[derive(Debug, Clone, PartialEq)]
pub struct OwnFmts {
    /// The measure's static format, that of a value without its own.
    fixed: Arc<str>,
    /// The format in the visual's own filter context.
    total: Arc<str>,
}

impl Col {
    /// Whether the total of the level of `rows` row fields and `cols` column fields was not computed.
    pub fn untotalled_at(&self, rows: usize, cols: usize) -> bool {
        self.untotalled.contains(&(rows, cols))
    }

    pub fn cf(&self) -> ColFmt {
        ColFmt {
            fmt: self.fmt.clone(),
            kind: self.kind.clone(),
            data_type: self.typ.clone(),
        }
    }
    /// [`Col::cf`] for a value of the data, `own` its own format when it has one ([`CellFormats`]).
    pub fn cf_as(&self, own: Option<&Arc<str>>) -> ColFmt {
        self.with(own.or(self.own.as_ref().map(|o| &o.fixed)))
    }
    /// Whether its values have formats of their own ([`Dataset::cf`]).
    pub fn has_own_formats(&self) -> bool {
        self.own.is_some()
    }
    /// The format of a total, in the visual's own filter context.
    pub fn total_cf(&self) -> ColFmt {
        self.with(self.own.as_ref().map(|o| &o.total))
    }
    fn with(&self, fmt: Option<&Arc<str>>) -> ColFmt {
        let mut cf = self.cf();
        if let Some(f) = fmt {
            cf.fmt = f.to_string();
        }
        cf
    }
    pub fn is_num_type(&self) -> bool {
        let t = self.typ.to_lowercase();
        ["int", "double", "decimal", "currency", "number", "float"]
            .iter()
            .any(|k| t.contains(k))
            || ((self.kind == "measure" || self.kind == "aggregation")
                && !["string", "text", "date", "time", "bool"]
                    .iter()
                    .any(|k| t.contains(k)))
    }
    pub fn is_date(&self) -> bool {
        let t = self.typ.to_lowercase();
        t.contains("date") || t.contains("time")
    }
}

pub fn is_num_col(c: &Col, rows: &[Vec<Value>], i: usize) -> bool {
    // a measure's type is not known before it runs: one that returns text is text
    let text_values = || {
        rows.iter()
            .take(20)
            .filter_map(|r| r.get(i))
            .find(|x| !x.is_null())
            .filter(|x| crate::fmt::infinite(x).is_none())
            .and_then(Value::as_str)
            .is_some_and(|s| !crate::fmt::is_iso_date(s))
    };
    if c.kind == "measure" && text_values() {
        return false;
    }
    if !c.typ.is_empty() || c.kind == "measure" || c.kind == "aggregation" {
        return c.is_num_type();
    }
    for r in rows.iter().take(20) {
        match r.get(i) {
            Some(Value::Null) | None => continue,
            Some(x) => return amount(x).is_some(),
        }
    }
    false
}

pub(crate) fn field_label(f: &Value) -> String {
    // the snapshot's own label (the visual's rename or Desktop's caption, translated), then
    // the translated caption, then the model name
    if !sk(f, "label").is_empty() {
        return sk(f, "label").to_string();
    }
    let name = if sk(f, "caption").is_empty() {
        sk(f, "name")
    } else {
        sk(f, "caption")
    };
    let func = sk(f, "function");
    let base = if name.is_empty() {
        if sk(f, "text").is_empty() {
            "?"
        } else {
            sk(f, "text")
        }
    } else {
        name
    };
    if !func.is_empty() && !name.is_empty() {
        format!("{func}({name})")
    } else {
        base.to_string()
    }
}

/// The data column name the engine gives an aggregation field (`crates/engine` preview).
fn engine_agg_name(f: &Value) -> String {
    let func = sk(f, "function");
    let label = match func {
        "Avg" => "Average",
        "Count" => "Count (Distinct)",
        "CountNonNull" => "Count",
        "StandardDeviation" => "Standard deviation",
        other => other,
    };
    format!("{label} of {}", sk(f, "name"))
}

fn agg_prefix(func: &str) -> Option<&'static str> {
    Some(match func.to_lowercase().as_str() {
        "sum" => "Sum of ",
        "avg" | "average" => "Average of ",
        "min" => "Min of ",
        "max" => "Max of ",
        "count" | "countnonnull" => "Count of ",
        "distinctcount" => "Count of distinct ",
        _ => return None,
    })
}

fn field_col(f: &Value, ctx: &Ctx<'_>) -> Col {
    let (kind, t, n, func) = (sk(f, "kind"), sk(f, "table"), sk(f, "name"), sk(f, "function"));
    let typ = match kind {
        "measure" => "double".to_string(),
        "aggregation" => {
            if func.to_lowercase().contains("count") {
                "int64".into()
            } else {
                "double".into()
            }
        }
        _ => ctx
            .types
            .get(&(t.to_string(), n.to_string()))
            .cloned()
            .unwrap_or_else(|| {
                if kind == "column" {
                    "string".into()
                } else {
                    String::new()
                }
            }),
    };
    let fmt = if kind == "measure" {
        ctx.fmts
            .get(&(t.to_string(), n.to_string()))
            .or_else(|| ctx.fmts_by_name.get(n))
            .cloned()
            .unwrap_or_default()
    } else if kind == "column" || (kind == "aggregation" && !func.to_lowercase().contains("count")) {
        // a column and its implicit Sum / Average / Min / Max… keep the column's format string
        ctx.col_fmts
            .get(&(t.to_string(), n.to_string()))
            .cloned()
            .unwrap_or_default()
    } else {
        String::new()
    };
    let shown = if sk(f, "caption").is_empty() {
        n
    } else {
        sk(f, "caption")
    };
    let of_agg = ctx.agg_name(func, shown).filter(|_| !n.is_empty());
    let label = sk(f, "label");
    let bare = (kind == "aggregation" && of_agg.as_ref().is_some_and(|a| label.is_empty() || label == a))
        .then(|| clip(shown, 200));
    let name = match of_agg {
        Some(a) if label.is_empty() => a,
        _ => field_label(f),
    };
    Col {
        name: clip(&name, 200),
        role: sk(f, "role").to_string(),
        rc: role_class(sk(f, "role")),
        kind: kind.to_string(),
        typ,
        fmt,
        own: None,
        func: func.to_string(),
        bare,
        spark: None,
        sort_keys: None,
        image: matches!(kind, "measure" | "column") && ctx.images.contains(&(t.to_string(), n.to_string())),
        place: ctx
            .places
            .get(&(t.to_string(), n.to_string()))
            .copied()
            .unwrap_or_default(),
        untotalled: Vec::new(),
        not_adding: false,
        second_axis: false,
    }
}

fn data_col(c: &Value, fields: &[Value], ctx: &Ctx<'_>) -> Col {
    let (name, role) = (sk(c, "name"), sk(c, "role"));
    let f = fields
        .iter()
        .find(|x| sk(x, "name") == name && (role.is_empty() || sk(x, "role") == role))
        .or_else(|| {
            fields
                .iter()
                .find(|x| sk(x, "name") == name || field_label(x) == name || sk(x, "text") == name)
        })
        .or_else(|| {
            // an aggregation's data column carries the engine's English name ("Count (Distinct)
            // of Amount")
            fields
                .iter()
                .find(|x| sk(x, "kind") == "aggregation" && engine_agg_name(x) == name)
        });
    let base = match f {
        Some(f) => field_col(f, ctx),
        None => Col {
            name: String::new(),
            role: String::new(),
            rc: Rc::None,
            kind: String::new(),
            typ: String::new(),
            fmt: ctx.fmts_by_name.get(name).cloned().unwrap_or_default(),
            own: None,
            func: String::new(),
            bare: None,
            spark: None,
            sort_keys: None,
            image: false,
            place: Meaning::Any,
            untotalled: Vec::new(),
            not_adding: false,
            second_axis: false,
        },
    };
    let rc = match role_class(role) {
        Rc::None => base.rc,
        r => r,
    };
    // the field's label in the UI language ("Count of Amount" for a distinct count, as Desktop
    // 2.158 names both counts; the data column keeps the engine's own name)
    let label = f.map(|f| sk(f, "label")).filter(|l| !l.is_empty());
    Col {
        name: if name.is_empty() {
            if base.name.is_empty() {
                "?".into()
            } else {
                base.name.clone()
            }
        } else if !sk(c, "caption").is_empty() {
            // a translated data column (M10.4): shown by its caption
            clip(sk(c, "caption"), 200)
        } else if let Some(l) = label {
            clip(l, 200)
        } else {
            clip(name, 200)
        },
        role: role.to_string(),
        rc,
        kind: if sk(c, "kind").is_empty() {
            base.kind.clone()
        } else {
            sk(c, "kind").to_string()
        },
        typ: if sk(c, "data_type").is_empty() {
            base.typ.clone()
        } else {
            sk(c, "data_type").to_string()
        },
        // a data column's own format wins (a "Show value as" percentage: `0.00%`)
        fmt: crate::fmt::plain_format(
            if sk(c, "format_string").is_empty() {
                base.fmt
            } else if get(c, "visual_format") == &Value::Bool(true) {
                // the visual's own format for the field: a lowercase `m` is minutes there
                crate::fmt::visual_date_format(&clip(sk(c, "format_string"), 200)).into_owned()
            } else {
                clip(sk(c, "format_string"), 200)
            },
            &ctx.loc,
        ),
        own: None,
        func: base.func,
        bare: base.bare,
        image: base.image,
        place: base.place,
        spark: (sk(c, "kind") == "sparkline").then(|| SparkStyle {
            x_name: clip(sk(c, "x_name"), 200),
            y_name: clip(sk(c, "y_name"), 200),
            ..SparkStyle::of(get(c, "sparkline"))
        }),
        sort_keys: sort_keys_of(c).map(std::sync::Arc::new),
        untotalled: untotalled(c),
        not_adding: get(c, "not_adding") == &Value::Bool(true),
        second_axis: false,
    }
}

/// The levels at which column `c` of the data has no total (`total_missing`), at most 81.
fn untotalled(c: &Value) -> Vec<(usize, usize)> {
    let at = |l: &Value, i: usize| l.get(i)?.as_u64().and_then(|n| usize::try_from(n).ok());
    arr(get(c, "total_missing"))
        .iter()
        .take(81)
        .filter_map(|l| Some((at(l, 0)?, at(l, 1)?)))
        .collect()
}

/// A sparkline column's look (`data.columns[].sparkline`, from the visual's
/// `objects.sparklines`): Desktop's defaults where it sets nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct SparkStyle {
    /// A column chart (else a line).
    pub column: bool,
    /// `None`: the theme's first data colour.
    pub color: Option<Rgb>,
    pub width: f32,
    /// The markers shown, as Power BI Desktop 2.159.1231.0 writes `markers`: bits 1 every point,
    /// 2 highest, 4 lowest, 8 first, 16 last, 32 negative, 128 isolated (the default, when
    /// `markers` is not written).
    pub markers: u32,
    pub marker_color: Option<Rgb>,
    /// `circle`, `square`, `diamond`, `triangle`, `x`, `shortDash`, `longDash`, `plus`.
    pub marker_shape: String,
    pub marker_size: f32,
    /// The X range of every cell of the column (the rows', totals' and subtotals'), when every
    /// point's X is a number or a date: a line places its points on it, as Desktop does.
    pub domain: Option<(f64, f64)>,
    /// The X values of every cell of the column in their order (each X written as JSON): a text
    /// X axis places each point at its value's place among them, and a column sparkline sizes
    /// its columns by their count, as Power BI Desktop 2.160.1233.0 draws them
    /// (docs/formats/sparklines.md "Seen in Desktop", 2026-12-13).
    pub xs: Vec<String>,
    /// The names of its X axis and its values (`data.columns[].x_name`, `y_name`), the labels of
    /// a point's tooltip.
    pub x_name: String,
    pub y_name: String,
}

impl SparkStyle {
    pub fn of(v: &Value) -> SparkStyle {
        let shape = sk(v, "marker_shape");
        SparkStyle {
            column: sk(v, "chart_type").eq_ignore_ascii_case("column"),
            color: Rgb::from_value(get(v, "color")),
            width: clampf(nk(v, "width", 1.5) as f32, 0.5, 10.0),
            markers: get(v, "markers")
                .as_f64()
                .filter(|n| n.is_finite() && *n >= 0.0)
                .map_or(128, |n| (n as u32) & 0xFF),
            marker_color: Rgb::from_value(get(v, "marker_color")),
            marker_shape: if shape.is_empty() || shape.len() > 20 {
                "circle".into()
            } else {
                shape.to_string()
            },
            marker_size: clampf(nk(v, "marker_size", 4.0) as f32, 1.0, 50.0),
            domain: None,
            xs: Vec::new(),
            x_name: String::new(),
            y_name: String::new(),
        }
    }
}

/// The X of a sparkline point `[x, y]` as a number: a number, or a date's OLE serial.
pub fn spark_x(p: &Value) -> Option<f64> {
    match p.get(0)? {
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()),
        Value::String(s) => iso_serial(s),
        _ => None,
    }
}

/// The X range over every cell of sparkline column `i` (rows, totals, subtotal levels); `None`
/// when a point's X is neither a number nor a date (a text axis) or there is no point.
fn spark_domain(ds: &Dataset, i: usize) -> Option<(f64, f64)> {
    let cells = ds
        .rows
        .iter()
        .chain(ds.totals.iter())
        .chain(ds.subtotals.iter().flat_map(|l| l.data.iter()))
        .filter_map(|r| r.get(i));
    let mut range: Option<(f64, f64)> = None;
    for c in cells {
        for p in get(c, "sparkline").as_array().into_iter().flatten().take(100) {
            let x = spark_x(p)?;
            range = Some(range.map_or((x, x), |(lo, hi)| (lo.min(x), hi.max(x))));
        }
    }
    range
}

/// Most X values a sparkline column keeps in its list ([`spark_xs`]).
const SPARK_XS: usize = 1000;

/// The X values of every cell of sparkline column `i` (rows, totals, subtotal levels), each
/// written as JSON, in the order the cells give them: each cell's points come in X order, so a
/// value not seen yet goes right after the cell's previous one.
fn spark_xs(ds: &Dataset, i: usize) -> Vec<String> {
    let cells = ds
        .rows
        .iter()
        .chain(ds.totals.iter())
        .chain(ds.subtotals.iter().flat_map(|l| l.data.iter()))
        .filter_map(|r| r.get(i));
    let mut out: Vec<String> = Vec::new();
    for c in cells {
        let mut at = 0usize;
        for p in get(c, "sparkline").as_array().into_iter().flatten().take(100) {
            let key = p.get(0).unwrap_or(&Value::Null).to_string();
            match out.iter().position(|k| *k == key) {
                Some(j) => at = j.saturating_add(1),
                None if out.len() < SPARK_XS => {
                    out.insert(at.min(out.len()), key);
                    at = at.saturating_add(1);
                }
                None => {}
            }
        }
    }
    out
}

/// The points of a sparkline cell (`{"sparkline": [[x, y], …]}`): the y of each, in order
/// (blank: `None`), at most 52 drawn as the engine sends them (a few more tolerated).
pub fn spark_points(x: &Value) -> Option<Vec<Option<f64>>> {
    let pts = get(x, "sparkline").as_array()?;
    Some(pts.iter().take(100).map(|p| p.get(1).and_then(fin)).collect())
}

/// Conditional formatting of one cell.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellStyle {
    pub bg: Option<Rgb>,
    pub fg: Option<Rgb>,
    pub fill: Option<Rgb>,
    pub bar: Option<(f32, f32, Rgb)>,
    /// The data bar's axis line: its place in the cell (0–1) and colour.
    pub bar_axis: Option<(f32, Rgb)>,
    /// Data bars' Show bar only: the value's text is not drawn.
    pub bar_only: bool,
    pub icon: Option<(String, String, String)>,
    /// The web address its text links to.
    pub url: Option<Arc<str>>,
    /// A chart's data label colour for this point.
    pub label: Option<Rgb>,
    /// A card's category label colour.
    pub cat: Option<Rgb>,
}

/// The formats of the values whose measure has a dynamic format string (`data.formats`): by data
/// column, then row. Empty without one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellFormats(HashMap<usize, Vec<Option<Arc<str>>>>);

impl CellFormats {
    pub fn get(&self, row: usize, col: usize) -> Option<&Arc<str>> {
        self.0.get(&col)?.get(row)?.as_ref()
    }

    /// The formats with each column at the place `to` gives it, those it gives none left out.
    pub fn moved(&self, to: impl Fn(usize) -> Option<usize>) -> CellFormats {
        CellFormats(
            self.0
                .iter()
                .filter_map(|(c, f)| Some((to(*c)?, f.clone())))
                .collect(),
        )
    }

    /// The formats of the rows `at`, in that order.
    pub fn of_rows(&self, at: &[usize]) -> CellFormats {
        let pick = |f: &Vec<Option<Arc<str>>>| at.iter().map(|r| f.get(*r).cloned().flatten()).collect();
        CellFormats(self.0.iter().map(|(c, f)| (*c, pick(f))).collect())
    }
}

/// `data.formats`: the formats of the rows, of each column's total, and of each subtotal level.
fn formats(
    d: &Value,
    loc: &crate::fmt::Locale,
) -> (CellFormats, HashMap<usize, Option<Arc<str>>>, Vec<CellFormats>) {
    let f = get(d, "formats");
    let texts: Vec<Arc<str>> = arr(get(f, "texts"))
        .iter()
        .take(200_000)
        .map(|t| Arc::from(crate::fmt::plain_format(clip(t.as_str().unwrap_or(""), 200), loc)))
        .collect();
    let text = |i: &Value| texts.get(usize::try_from(i.as_u64()?).ok()?).cloned();
    let (mut rows, mut total, mut levels) =
        (CellFormats::default(), HashMap::new(), Vec::<CellFormats>::new());
    for e in arr(get(f, "columns")).iter().take(MAX_FIELDS) {
        let Some(c) = get(e, "c").as_u64().and_then(|c| usize::try_from(c).ok()) else {
            continue;
        };
        rows.0.insert(
            c,
            arr(get(e, "rows")).iter().take(most_rows(d)).map(text).collect(),
        );
        total.insert(c, text(get(e, "total")));
        for (i, l) in arr(get(e, "subtotals")).iter().take(64).enumerate() {
            if levels.len() <= i {
                levels.resize_with(i + 1, CellFormats::default);
            }
            if let Some(slot) = levels.get_mut(i) {
                slot.0.insert(c, arr(l).iter().take(MAX_ROWS).map(text).collect());
            }
        }
    }
    (rows, total, levels)
}

#[derive(Debug, Clone, Default)]
pub struct Dataset {
    /// No field, or no values for them.
    pub empty: bool,
    /// What tells the data of a long table from any other ([`crate::kept_grid`]).
    pub(crate) mark: Option<u64>,
    pub cols: Vec<Col>,
    pub rows: Vec<Vec<Value>>,
    pub truncated: bool,
    pub styles: HashMap<(usize, usize), CellStyle>,
    /// The formats of the rows' values (a total's: [`Col::total_cf`]).
    pub fmts: CellFormats,
    /// Why values are left without their dynamic format (`data.formats_reason`).
    pub unformatted_values: Option<String>,
    /// Filters were ignored (the reason).
    pub note: Option<String>,
    /// The engine's total row (one cell per column, evaluated in the grand-total filter
    /// context); `None`: the renderer adds the additive columns up, but for those that say they
    /// have none ([`Col::untotalled_at`]).
    pub totals: Option<Vec<Value>>,
    /// Why conditional formatting that reads measures was not applied.
    pub unformatted: Option<String>,
    /// A matrix's subtotal levels from the engine (`data.subtotals`), empty without them.
    pub subtotals: Vec<Level>,
    /// Displayed levels of a matrix's row hierarchy (`data.row_levels`); `None`: every level.
    /// (One level of column groups is drawn.)
    pub row_levels: Option<usize>,
    /// The matrix's row and column expansion (`data.row_expansion` / `column_expansion`).
    pub row_exp: Option<Expansion>,
    pub col_exp: Option<Expansion>,
    /// Per-level subtotal switches (`data.row_level_totals` / `column_level_totals`), by level
    /// (the top field's entry is the grand total); empty when per-level settings are off.
    pub row_level_totals: Vec<LevelTotal>,
    pub col_level_totals: Vec<LevelTotal>,
    /// Rows of the whole result ([`whole_rows`]), more than `rows` when truncated.
    pub total_rows: Option<usize>,
    /// The whole result has more rows than `total_rows` can say (`data.total_rows_over`).
    pub over: bool,
    /// The whole result's rows before `rows`: a window read past the snapshot's rows
    /// (`data.offset`, `visual.rows`, #35); 0 for the snapshot's own. A matrix's window counts
    /// body rows instead ([`Dataset::body`]).
    pub offset: usize,
    /// A window of a matrix's body rows (`data.body`, `visual.rows`, #35): `offset` is its first
    /// body row in the whole matrix.
    pub body: Option<BodyWindow>,
    /// A window of a chart's categories (`data.categories`, `visual.rows`, #35): the rows its
    /// data gives are those of `count` categories from category `offset` of the whole result.
    pub cats: Option<CatWindow>,
    /// A window of a chart's small multiples (`data.multiples`, `visual.rows`, #35): the rows its
    /// data gives are those of `count` multiples from multiple `offset` of the `all` the whole
    /// result has, in the grid's order (`crate::multiple_ranks`).
    pub multiples: Option<CatWindow>,
    /// The legend's values over the whole visual, for a small multiple's panel: its series keep
    /// their place and colour whichever of them the panel has.
    pub legend: Vec<Value>,
    /// `data.highlights`: the highlighted part of each row (a selection in another visual).
    pub hl: Option<Vec<Vec<Value>>>,
    /// `data.rest`: the groups past those given, as one part of the whole.
    pub rest: Option<Rest>,
    /// `data.line_highlights`: the lit values of a line beside a legend, a row for each category.
    pub line_hl: Option<Vec<Vec<Value>>>,
    /// `data.row_colors`: colours a conditional format sets row by row on a property of
    /// BIcraft's own visuals (`object.property` to one `#RRGGBB` or `None` per row).
    pub row_colors: std::collections::BTreeMap<String, Vec<Option<String>>>,
    /// `data.error_bars`: each error bar's series column and its bounds per row.
    pub errs: Vec<ErrRows>,
    /// The estimates and limits of the chart's analytics.
    pub analytics: Analytics,
    /// `data.gradient_legend`: the range and colours of a chart's gradient data colours.
    pub gradient: Option<GradientLegend>,
    /// `data.scatter`: what a scatter chart of many points says of all of them.
    pub(crate) crowd: Option<crate::crowd::Crowd>,
    /// How many of a map's places are found nowhere, when the data gives some of its rows.
    pub(crate) missed_places: usize,
    /// How each column's values display, worked out once ([`Dataset::shown_as`]).
    pub(crate) shown: Shown,
}

/// The columns' formats once asked for; a copy, whose columns may be others, asks again.
#[derive(Debug, Default)]
pub(crate) struct Shown(std::sync::OnceLock<Vec<ColFmt>>);

impl Clone for Shown {
    fn clone(&self) -> Shown {
        Shown::default()
    }
}

/// A chart's gradient data colours (`data.gradient_legend`): the rule field's lowest and highest
/// value and the gradient's colours from the lowest to the highest (two to eight).
#[derive(Debug, Clone)]
pub struct GradientLegend {
    pub min: f64,
    pub max: f64,
    pub colors: Vec<Rgb>,
}

impl Dataset {
    /// The rows of the others for each series, of a ribbon chart.
    fn rest_by_series(&self) -> impl Iterator<Item = &Vec<Value>> {
        self.rest.iter().filter(|r| r.by_series).flat_map(|r| &r.rows)
    }

    /// What a chart draws for a wider group than its rows, as the engine evaluated it (a combo's line
    /// beside a legend, a donut's number, a waterfall's columns with a breakdown: G1170); `None`:
    /// its rows add up to it.
    pub fn wider(&self) -> Option<&Level> {
        self.subtotals.first().filter(|l| l.cols == 0)
    }

    /// Whether [`Dataset::wider`] could not be computed for column `c`, whose rows do not add up to it.
    pub fn no_wider(&self, c: usize) -> bool {
        self.cols.get(c).is_some_and(|c| !c.untotalled.is_empty())
    }

    /// The legend's values over the whole result, when its data is a window of it.
    fn whole_series(&self) -> impl Iterator<Item = &Value> {
        self.cats.iter().chain(&self.multiples).flat_map(|w| &w.series)
    }

    /// [`Dataset::cf`], without a copy of the column's own.
    pub(crate) fn shown_as(&self, row: usize, col: usize) -> Option<std::borrow::Cow<'_, ColFmt>> {
        use std::borrow::Cow;
        let own = self.fmts.get(row, col).is_some() || self.cols.get(col)?.own.is_some();
        if own {
            return self.cf(row, col).map(Cow::Owned);
        }
        let all = self
            .shown
            .0
            .get_or_init(|| self.cols.iter().map(Col::cf).collect());
        all.get(col).map(Cow::Borrowed)
    }

    /// How the value of row `row`, column `col` displays.
    pub fn cf(&self, row: usize, col: usize) -> Option<ColFmt> {
        Some(self.cols.get(col)?.cf_as(self.fmts.get(row, col)))
    }

    /// [`Dataset::cf`] of a value of `row`, one of `rows` itself (found by address).
    pub fn cf_in(&self, row: &[Value], col: usize) -> Option<ColFmt> {
        if self.fmts.0.is_empty() {
            return self.cols.get(col).map(Col::cf);
        }
        let k = self.rows.iter().position(|r| std::ptr::eq(r.as_slice(), row));
        Some(self.cols.get(col)?.cf_as(k.and_then(|k| self.fmts.get(k, col))))
    }
}

fn gradient_legend(v: &Value) -> Option<GradientLegend> {
    let colors: Vec<Rgb> = arr(get(v, "colors"))
        .iter()
        .take(8)
        .filter_map(Rgb::from_value)
        .collect();
    let (min, max) = (fin(get(v, "min"))?, fin(get(v, "max"))?);
    (colors.len() >= 2 && min <= max).then_some(GradientLegend { min, max, colors })
}

/// `data.anomalies`, `data.forecast`, `data.lines` and `data.analytics_limits`.
#[derive(Debug, Clone, Default)]
pub struct Analytics {
    /// The anomalies' data column and each row's estimate.
    pub anomalies: Option<(usize, Vec<Option<crate::anomaly::Expected>>)>,
    pub forecast: Option<Forecasts>,
    /// The analysis lines' values, from every row of the result.
    pub lines: Vec<crate::lines::Lines>,
    pub limits: Vec<crate::limits::Limit>,
}

/// `data.forecast`: the data column forecast and, per legend value (`Null` without a legend), the
/// axis value and value of the last point used, then of each point forecast with its interval.
#[derive(Debug, Clone, Default)]
pub struct Forecasts {
    pub column: usize,
    pub series: Vec<ForecastLine>,
}

/// One series' forecast.
#[derive(Debug, Clone)]
pub struct ForecastLine {
    pub legend: Value,
    pub from: (f64, f64),
    pub steps: Vec<crate::forecast::Step>,
}

impl Analytics {
    /// Whether the analytics of `kind` are drawn: no limit says they are not.
    pub fn draws(&self, kind: &str) -> bool {
        !self.limits.iter().any(|l| l.kind == kind && !l.drawn)
    }

    fn of(d: &Value) -> Analytics {
        let bounded = |x: &Value| fin(x).filter(|n| n.abs() <= 1e18);
        let a = get(d, "anomalies");
        let anomalies = get(a, "column")
            .as_u64()
            .and_then(|c| usize::try_from(c).ok())
            .map(|c| {
                let (expected, low, high) =
                    (arr(get(a, "expected")), arr(get(a, "low")), arr(get(a, "high")));
                let flags = arr(get(a, "anomaly"));
                let rows = (0..expected.len().min(crate::anomaly::MAX_POINTS))
                    .map(|i| {
                        Some(crate::anomaly::Expected {
                            expected: expected.get(i).and_then(bounded)?,
                            low: low.get(i).and_then(bounded)?,
                            high: high.get(i).and_then(bounded)?,
                            anomaly: flags.get(i) == Some(&Value::Bool(true)),
                        })
                    })
                    .collect();
                (c, rows)
            });
        let f = get(d, "forecast");
        let forecast = get(f, "column")
            .as_u64()
            .and_then(|c| usize::try_from(c).ok())
            .map(|column| Forecasts {
                column,
                series: arr(get(f, "series"))
                    .iter()
                    .take(12)
                    .filter_map(|s| {
                        let from = get(s, "from");
                        Some(ForecastLine {
                            legend: get(s, "legend").clone(),
                            from: (
                                crate::forecast::axis_value(get(from, "at"))?,
                                bounded(get(from, "value"))?,
                            ),
                            steps: arr(get(s, "steps"))
                                .iter()
                                .take(crate::forecast::MAX_STEPS)
                                .filter_map(|p| {
                                    Some(crate::forecast::Step {
                                        x: crate::forecast::axis_value(get(p, "at"))?,
                                        value: bounded(get(p, "value"))?,
                                        low: bounded(get(p, "low"))?,
                                        high: bounded(get(p, "high"))?,
                                    })
                                })
                                .collect(),
                        })
                    })
                    .collect(),
            });
        Analytics {
            anomalies,
            forecast,
            lines: crate::lines::of_data(d),
            limits: crate::limits::of_data(d),
        }
    }
}

/// One error bar's bounds (`data.error_bars` entry): per row, the upper and lower value.
#[derive(Debug, Clone, Default)]
pub struct ErrRows {
    pub column: usize,
    pub upper: Vec<Option<f64>>,
    pub lower: Vec<Option<f64>>,
}

/// `data.error_bars`, at most 12 entries.
fn err_rows(d: &Value) -> Vec<ErrRows> {
    let nums = |x: &Value| -> Vec<Option<f64>> {
        arr(x)
            .iter()
            .take(MAX_ROWS)
            .map(|n| fin(n).map(|n| n.clamp(-MOST_DRAWN, MOST_DRAWN)))
            .collect()
    };
    arr(get(d, "error_bars"))
        .iter()
        .take(12)
        .filter_map(|e| {
            Some(ErrRows {
                column: usize::try_from(get(e, "column").as_u64()?).ok()?,
                upper: nums(get(e, "upper")),
                lower: nums(get(e, "lower")),
            })
        })
        .collect()
}

/// One subtotal level of a matrix: the leading `rows` row fields and `cols` column fields kept,
/// one row per member combination (a cell per column, null under the dropped fields). A chart's
/// one level is what it draws without its legend, its slices or its breakdown ([`Dataset::wider`]).
#[derive(Debug, Clone, Default)]
pub struct Level {
    pub rows: usize,
    pub cols: usize,
    pub data: Vec<Vec<Value>>,
    /// The formats of its values.
    pub fmts: CellFormats,
    /// The bounds of the error bars of its rows.
    pub errs: Vec<ErrRows>,
}

/// `data.subtotals` (at most 64 levels).
fn levels(d: &Value, fmts: &[CellFormats]) -> Vec<Level> {
    arr(get(d, "subtotals"))
        .iter()
        .take(64)
        .enumerate()
        .filter_map(|(i, l)| {
            Some(Level {
                rows: usize::try_from(get(l, "rows").as_u64()?).ok()?,
                cols: usize::try_from(get(l, "columns").as_u64()?).ok()?,
                data: arr(get(l, "data"))
                    .iter()
                    .filter_map(Value::as_array)
                    .take(MAX_ROWS)
                    .cloned()
                    .collect(),
                fmts: fmts.get(i).cloned().unwrap_or_default(),
                errs: err_rows(l),
            })
        })
        .collect()
}

/// Gives each column of `totals` (their format in the visual's own filter context, when it is not
/// the static one) its [`Col::own`], and as `fmt` that total's format when its values' formats all
/// write the same text around the digits, none when they do not or when it writes no digit: a
/// value drawn without its cell, as an axis' tick, is then a plain number.
fn settle_formats(
    cols: &mut [Col],
    totals: HashMap<usize, Option<Arc<str>>>,
    rows: &[Vec<Value>],
    fmts: &CellFormats,
    levels: &[Level],
) {
    for (c, total) in totals {
        let Some(col) = cols.get_mut(c) else { continue };
        let fixed: Arc<str> = std::mem::take(&mut col.fmt).into();
        let total = total.unwrap_or_else(|| fixed.clone());
        let mut met: HashSet<&str> = HashSet::new();
        let parts = levels.iter().map(|l| (l.data.as_slice(), &l.fmts));
        for (rows, fmts) in std::iter::once((rows, fmts)).chain(parts) {
            for (k, r) in rows.iter().enumerate() {
                if r.get(c).is_some_and(|x| !x.is_null()) {
                    met.insert(fmts.get(k, c).unwrap_or(&fixed));
                }
            }
        }
        let shared = crate::fmt::around(&total);
        if shared.is_some() && met.iter().all(|f| crate::fmt::around(f) == shared) {
            col.fmt = total.to_string();
        }
        col.own = Some(OwnFmts { fixed, total });
    }
}

/// A window of a matrix's body rows (`data.body`, #35): the rows its data gives are the members
/// above the window (`lead` rows, read so that its rows keep their place in the hierarchy), then
/// `count` body rows; the whole matrix has `all` body rows, its deepest at level `depth`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BodyWindow {
    pub all: usize,
    pub lead: usize,
    pub count: usize,
    pub depth: usize,
}

/// Most items (rows, body rows, categories, steps, multiples) a visual's window places itself among:
/// the largest offset `visual.rows` takes. Numbers only: what is drawn are the window's.
pub const MAX_ITEMS: usize = 2_000_000_000;

/// A window of a chart's categories (`data.categories`, #35): its rows are those of `lead`
/// categories above the window (a waterfall's previous category, from which its first steps
/// change), then of `count` categories from category `offset` of the `all` the whole result has;
/// `series` the legend's values over the whole result, in order of first appearance, so the
/// series and their colours are the same in every window; `steps`, for a waterfall with a
/// breakdown, (every step, the steps before category `offset`); `sampled`, over a continuous
/// axis, the categories of the whole result its points were reduced from
/// (`bicraft_render::continuous_keep`): the window then holds every category the chart draws,
/// up to [`crate::sampling::MAX_POINTS`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CatWindow {
    pub all: usize,
    pub offset: usize,
    pub lead: usize,
    pub count: usize,
    pub series: Vec<Value>,
    pub steps: Option<(usize, usize)>,
    pub sampled: Option<usize>,
    /// Of a slicer of several fields: how many items above the first row's are listed before the window.
    pub within: usize,
    /// Of a slicer of several fields: some items have rows that the window does not give.
    pub in_part: bool,
}

fn cat_window(v: &Value) -> Option<CatWindow> {
    let n = |x: &Value, k: &str| get(x, k).as_u64().and_then(|n| usize::try_from(n).ok());
    let all = n(v, "all")?.min(MAX_ITEMS);
    let offset = n(v, "offset")?.min(all);
    let steps = get(v, "steps");
    let sampled = n(v, "sampled");
    Some(CatWindow {
        all,
        offset,
        lead: n(v, "lead").unwrap_or(0).min(offset).min(1),
        within: n(v, "within").unwrap_or(0).min(crate::slicer_levels::MAX_LEVELS),
        in_part: get(v, "in_part") == &Value::Bool(true),
        count: n(v, "count")?
            .min(all.saturating_sub(offset))
            .min(if sampled.is_some() {
                crate::sampling::MAX_POINTS
            } else {
                1_000
            }),
        sampled,
        series: arr(get(v, "series")).iter().take(1_000).cloned().collect(),
        steps: n(steps, "all").map(|a| {
            let a = a.min(MAX_ITEMS);
            (a, n(steps, "offset").unwrap_or(0).min(a))
        }),
    })
}

fn body_window(v: &Value) -> Option<BodyWindow> {
    let n = |k: &str| {
        get(v, k)
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .map(|n| n.min(MAX_ITEMS))
    };
    Some(BodyWindow {
        all: n("rows")?,
        lead: n("lead").unwrap_or(0).min(8),
        count: n("count")?,
        depth: n("depth").unwrap_or(0).min(8),
    })
}

/// One hierarchy's expansion (`data.row_expansion`): per level whether its members are
/// expanded, and the member paths that are the exceptions (keys of `key_of`, joined by U+0001).
#[derive(Debug, Clone, Default)]
pub struct Expansion {
    pub open: Vec<bool>,
    pub toggled: std::collections::HashSet<String>,
}

impl Expansion {
    /// Whether the member at `path` (top value first) of a `n`-level hierarchy shows its
    /// children.
    pub fn expanded(&self, path: &[Value], n: usize) -> bool {
        let d = path.len();
        if d == 0 || d >= n {
            return false;
        }
        let key = path.iter().map(key_of).collect::<Vec<_>>().join("\u{1}");
        self.open.get(d - 1).copied().unwrap_or(false) ^ self.toggled.contains(&key)
    }
}

pub(crate) fn expansion(v: &Value) -> Option<Expansion> {
    let o = v.as_object()?;
    Some(Expansion {
        open: arr(o.get("open").unwrap_or(&Value::Null))
            .iter()
            .take(8)
            .map(|x| x.as_bool() == Some(true))
            .collect(),
        toggled: arr(o.get("toggled").unwrap_or(&Value::Null))
            .iter()
            .take(2000)
            .filter_map(Value::as_array)
            .map(|p| p.iter().take(8).map(key_of).collect::<Vec<_>>().join("\u{1}"))
            .collect(),
    })
}

/// One level's subtotal switch and label (`data.row_level_totals`).
#[derive(Debug, Clone, Default)]
pub struct LevelTotal {
    pub show: bool,
    pub label: Option<String>,
}

pub(crate) fn level_totals(v: &Value) -> Vec<LevelTotal> {
    arr(v)
        .iter()
        .take(8)
        .map(|l| LevelTotal {
            show: get(l, "show").as_bool() != Some(false),
            label: get(l, "label").as_str().map(|s| clip(s, 200)),
        })
        .collect()
}

fn web_url(v: &Value) -> bool {
    let t = st(v);
    !t.is_empty()
        && t.len() <= 2048
        && !t.chars().any(char::is_whitespace)
        && (t.to_ascii_lowercase().starts_with("http://") || t.to_ascii_lowercase().starts_with("https://"))
}

/// Rows of the whole result `d` (a visual's `data`) the reader can scroll through: `total_rows`,
/// or, of a large table that gives its first rows and only says it has more than
/// `total_rows_over`, that number and one; not those it says are not read ([`further::Unread`]).
///
/// [`further::Unread`]: crate::further::Unread
pub(crate) fn whole_rows(d: &Value) -> Option<usize> {
    let count = |k: &str| get(d, k).as_u64().and_then(|n| usize::try_from(n).ok());
    let all = count("total_rows").or_else(|| count("total_rows_over")?.checked_add(1))?;
    Some(crate::further::read_to(d).map_or(all, |n| n.min(all)))
}

/// Most fields of a visual that are read: a table's most columns, a matrix's most values.
pub const MAX_FIELDS: usize = 200;

/// How many columns of visual `v`'s data past [`MAX_FIELDS`] are left out.
pub fn fields_left(v: &Value) -> usize {
    arr(get(get(v, "data"), "columns"))
        .iter()
        .skip(MAX_FIELDS)
        .filter(|c| get(c, "hidden") != &Value::Bool(true))
        .count()
}

pub fn dataset(v: &Value, ctx: &Ctx<'_>) -> Dataset {
    let fields: Vec<Value> = arr(get(v, "fields"))
        .iter()
        .filter(|f| f.is_object())
        .take(MAX_FIELDS)
        .cloned()
        .collect();
    let d = get(v, "data");
    if d.is_object() && sk(d, "status") == "ok" {
        let mut cols: Vec<Col> = arr(get(d, "columns"))
            .iter()
            .take(MAX_FIELDS)
            .map(|c| data_col(c, &fields, ctx))
            .collect();
        if !cols.is_empty() {
            let rows: Vec<Vec<Value>> = arr(get(d, "rows"))
                .iter()
                .filter_map(Value::as_array)
                .take(most_rows(d))
                .cloned()
                .collect();
            let mut styles = HashMap::new();
            for s in arr(get(d, "cell_styles")).iter().take(50_000) {
                let (Some(r), Some(c)) = (get(s, "r").as_u64(), get(s, "c").as_u64()) else {
                    continue;
                };
                let bar = get(s, "bar");
                let bc = Rgb::from_value(get(bar, "color"));
                let ic = get(s, "icon");
                let iname = sk(ic, "name");
                // Icons › Field value: the field's image URL (a `data:` URL, drawn as an image
                // in a table's text cells only)
                let iurl = sk(ic, "url");
                let name = if iurl.starts_with("data:image/") {
                    Some(iurl)
                } else {
                    (!iname.is_empty()
                        && iname.len() <= 100
                        && iname
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                    .then_some(iname)
                };
                let icon = name.map(|n| {
                    (
                        n.to_string(),
                        sk(ic, "position").to_string(),
                        sk(ic, "align").to_string(),
                    )
                });
                styles.insert(
                    (r as usize, c as usize),
                    CellStyle {
                        bg: Rgb::from_value(get(s, "bg")),
                        fg: Rgb::from_value(get(s, "fg")),
                        fill: Rgb::from_value(get(s, "fill")),
                        bar: bc.map(|c| {
                            (
                                clampf(nk(bar, "from", 0.0) as f32, 0.0, 1.0),
                                clampf(nk(bar, "to", 0.0) as f32, 0.0, 1.0),
                                c,
                            )
                        }),
                        bar_axis: Rgb::from_value(get(bar, "axis_color"))
                            .filter(|_| bc.is_some())
                            .map(|c| (clampf(nk(bar, "axis", 0.0) as f32, 0.0, 1.0), c)),
                        bar_only: bc.is_some() && get(bar, "only") == &Value::Bool(true),
                        icon,
                        url: web_url(get(s, "url")).then(|| sk(s, "url").into()),
                        label: Rgb::from_value(get(s, "label")),
                        cat: Rgb::from_value(get(s, "cat")),
                    },
                );
            }
            let note = (get(d, "filters_ignored") == &Value::Bool(true)).then(|| {
                let r = sk(d, "filters_ignored_reason");
                clip(if r.is_empty() { "filters not applied" } else { r }, 600)
            });
            let (fmts, totals, level_fmts) = formats(d, &ctx.loc);
            let subtotals = levels(d, &level_fmts);
            settle_formats(&mut cols, totals, &rows, &fmts, &subtotals);
            let table = ["tableEx", "table", "pivotTable", "matrix"]
                .iter()
                .any(|t| sk(v, "type").eq_ignore_ascii_case(t));
            let mut ds = Dataset {
                mark: (table && rows.len() >= crate::kept_grid::KEPT_FROM)
                    .then(|| crate::kept_grid::of_data(d)),
                fmts,
                unformatted_values: Some(sk(d, "formats_reason"))
                    .filter(|r| !r.is_empty())
                    .map(|r| clip(r, 600)),
                legend: Vec::new(),
                empty: false,
                cols,
                rows,
                truncated: get(d, "truncated") == &Value::Bool(true),
                styles,
                note,
                totals: get(d, "totals").as_array().cloned(),
                unformatted: Some(sk(d, "formatting_ignored_reason"))
                    .filter(|r| !r.is_empty())
                    .map(|r| clip(r, 600)),
                subtotals,
                row_levels: get(d, "row_levels")
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok()),
                row_exp: expansion(get(d, "row_expansion")),
                col_exp: expansion(get(d, "column_expansion")),
                row_level_totals: level_totals(get(d, "row_level_totals")),
                col_level_totals: level_totals(get(d, "column_level_totals")),
                total_rows: whole_rows(d).map(|n| n.min(MAX_ITEMS)),
                over: get(d, "total_rows").is_null() && get(d, "total_rows_over").is_number(),
                offset: get(d, "offset")
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .map_or(0, |n| n.min(MAX_ITEMS)),
                body: body_window(get(d, "body")),
                cats: cat_window(get(d, "categories")),
                multiples: cat_window(get(d, "multiples")),
                errs: err_rows(d),
                analytics: Analytics::of(d),
                gradient: gradient_legend(get(d, "gradient_legend")),
                crowd: crate::crowd::Crowd::of(get(d, crate::crowd::KEY)),
                missed_places: get(d, "missed_places")
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .unwrap_or(0),
                shown: Shown::default(),
                row_colors: crate::bvis::fills_of(get(d, "row_colors")),
                hl: lit(get(d, "highlights"), most_rows(d)),
                rest: Rest::of(d),
                line_hl: lit(get(d, "line_highlights"), MAX_ROWS),
            };
            for i in 0..ds.cols.len() {
                if ds.cols.get(i).is_some_and(|c| c.spark.is_some()) {
                    let d = spark_domain(&ds, i);
                    let xs = spark_xs(&ds, i);
                    if let Some(st) = ds.cols.get_mut(i).and_then(|c| c.spark.as_mut()) {
                        st.domain = d;
                        st.xs = xs;
                    }
                }
            }
            // hidden fields (visual calculations' inputs) stay in the data, not on the visual
            let hidden: Vec<bool> = arr(get(d, "columns"))
                .iter()
                .take(MAX_FIELDS)
                .map(|c| get(c, "hidden") == &Value::Bool(true))
                .collect();
            if hidden.iter().any(|h| *h) {
                drop_hidden(&mut ds, &hidden);
            }
            if sk(v, "type").eq_ignore_ascii_case("lineChart") {
                second_axis_alone(&mut ds.cols);
            }
            return ds;
        }
    }
    // no values: none is made up ([`crate::without`] says why)
    Dataset {
        empty: true,
        ..Dataset::default()
    }
}

/// The most rows read of data `d`: those of a scatter chart made to draw its points are more than another's.
fn most_rows(d: &Value) -> usize {
    match get(d, crate::crowd::KEY).is_object() {
        true => crate::crowd::MOST,
        false => MAX_ROWS,
    }
}

/// The rows of a highlight, at most `most`, as many cells of each as columns are read.
fn lit(rows: &Value, most: usize) -> Option<Vec<Vec<Value>>> {
    let cells = |x: &Value| -> Vec<Value> { arr(x).iter().take(MAX_FIELDS).cloned().collect() };
    Some(rows.as_array()?.iter().take(most).map(cells).collect())
}

/// A line chart with a legend whose only values are on the secondary axis draws a line for each member of
/// the legend, its axis on the right (Power BI Desktop 2.161.851.0, G1180): those values are the ones split.
fn second_axis_alone(cols: &mut [Col]) {
    let has = |rc: Rc| cols.iter().any(|c| c.rc == rc);
    if !has(Rc::Leg) || has(Rc::Val) || has(Rc::None) {
        return;
    }
    for c in cols.iter_mut().filter(|c| c.rc == Rc::Y2) {
        (c.rc, c.second_axis) = (Rc::Val, true);
    }
}

/// `ds` without the columns `hidden` flags (their cells, totals, subtotals, styles, highlights
/// and error bars).
fn drop_hidden(ds: &mut Dataset, hidden: &[bool]) {
    let shown = |i: usize| !hidden.get(i).copied().unwrap_or(false);
    // old column index -> new
    let mut new_of: Vec<Option<usize>> = Vec::with_capacity(ds.cols.len());
    let mut n = 0usize;
    for i in 0..ds.cols.len() {
        if shown(i) {
            new_of.push(Some(n));
            n += 1;
        } else {
            new_of.push(None);
        }
    }
    let moved = |c: usize| new_of.get(c).copied().flatten();
    let bars = |e: &mut Vec<ErrRows>| {
        *e = std::mem::take(e)
            .into_iter()
            .filter_map(|e| {
                Some(ErrRows {
                    column: moved(e.column)?,
                    ..e
                })
            })
            .collect();
    };
    let keep_row = |r: &[Value]| -> Vec<Value> {
        r.iter()
            .enumerate()
            .filter(|(i, _)| shown(*i))
            .map(|(_, x)| x.clone())
            .collect()
    };
    ds.cols = std::mem::take(&mut ds.cols)
        .into_iter()
        .enumerate()
        .filter(|(i, _)| shown(*i))
        .map(|(_, c)| c)
        .collect();
    for r in &mut ds.rows {
        *r = keep_row(r);
    }
    if let Some(t) = &mut ds.totals {
        *t = keep_row(t);
    }
    for l in &mut ds.subtotals {
        for r in &mut l.data {
            *r = keep_row(r);
        }
        l.fmts = l.fmts.moved(moved);
        bars(&mut l.errs);
    }
    ds.fmts = ds.fmts.moved(moved);
    let rest = ds
        .rest
        .as_mut()
        .into_iter()
        .flat_map(|r| [Some(&mut r.rows), r.hl.as_mut()]);
    for h in [ds.hl.as_mut(), ds.line_hl.as_mut()]
        .into_iter()
        .chain(rest)
        .flatten()
    {
        for r in h.iter_mut() {
            *r = keep_row(r);
        }
    }
    ds.styles = std::mem::take(&mut ds.styles)
        .into_iter()
        .filter_map(|((r, c), st)| new_of.get(c).copied().flatten().map(|c| ((r, c), st)))
        .collect();
    bars(&mut ds.errs);
    ds.analytics.anomalies =
        std::mem::take(&mut ds.analytics.anomalies).and_then(|(c, rows)| Some((moved(c)?, rows)));
    ds.analytics.forecast = std::mem::take(&mut ds.analytics.forecast).and_then(|f| {
        Some(Forecasts {
            column: moved(f.column)?,
            ..f
        })
    });
    ds.analytics.lines = std::mem::take(&mut ds.analytics.lines)
        .into_iter()
        .filter_map(|mut l| {
            l.column = moved(l.column)?;
            Some(l)
        })
        .collect();
}

// --- visual format ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct FontSpec {
    pub family: Option<String>,
    pub weight: Option<u16>,
    pub italic: bool,
    pub underline: bool,
}

pub(crate) fn font_of(o: &Value, title: bool) -> FontSpec {
    let fam = sk(o, "font_family");
    let lf = fam.to_lowercase();
    FontSpec {
        family: (!fam.is_empty()).then(|| safe_font(fam)),
        weight: match get(o, "bold") {
            Value::Bool(true) => Some(700),
            Value::Bool(false) if title => Some(400),
            _ if lf.contains("semibold") => Some(600),
            _ if lf.contains("light") => Some(300),
            _ => None,
        },
        italic: get(o, "italic") == &Value::Bool(true),
        underline: get(o, "underline") == &Value::Bool(true),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}
pub fn align_of(s: &str) -> Align {
    match s.to_lowercase().as_str() {
        "center" => Align::Center,
        "right" => Align::Right,
        _ => Align::Left,
    }
}

#[derive(Debug, Clone, Default)]
pub struct Axis {
    pub show: bool,
    pub title: bool,
    pub text: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub log: bool,
    /// `labelDisplayUnits` (0 auto, 1 none, 1000…).
    pub units: Option<f64>,
    pub gridlines: bool,
    /// The gridlines' colour, width (px) and style (`gridlineColor`, `gridlineThickness`,
    /// `gridlineStyle`) when the report or its theme sets them.
    pub grid_color: Option<Rgb>,
    pub grid_width: Option<f32>,
    pub grid_style: String,
    pub color: Option<Rgb>,
    /// The labels' font: its family, weight and slope, where the report sets them.
    pub font: FontSpec,
    /// The axis title's colour (`titleColor`) when the report sets one.
    pub title_color: Option<Rgb>,
    /// Label font size (px) when the report sets one.
    pub px: Option<f32>,
    /// Category axis: gap between bars, 0..0.9 of the category width (`innerPadding` %).
    pub inner_padding: Option<f32>,
    /// Category axis: minimum category width (px) before the chart scrolls.
    pub category_width: Option<f32>,
    /// Category axis of several levels: its names on one line (`concatenateLabels`), or a row for each
    /// level; `None`: by their number ([`crate::axis_rows`]).
    pub concatenate: Option<bool>,
    /// Category axis: most of the plot the labels may take (`maxMarginFactor` %, 0..1).
    pub max_margin: Option<f32>,
    /// Category axis type (`axisType`): `Some(true)` continuous (`Scalar`), `Some(false)`
    /// categorical, `None` unset (a date category is then continuous, as in Desktop).
    pub continuous: Option<bool>,
    /// Category axis `start` / `end` read as dates (OLE serials, days): an ISO date text (a
    /// `datetime'…'` literal), an OLE serial, or milliseconds since 1970 (above 1e8).
    pub min_date: Option<f64>,
    pub max_date: Option<f64>,
    /// A small multiple's value axis: the range of every panel's values, which each panel's
    /// scale takes in, so the panels share one scale.
    pub shared: Option<(f64, f64)>,
    /// A small multiple's value axis whose labels a neighbouring panel draws: its labels are not
    /// drawn, their room is kept, so its plot lines up with the panel that draws them.
    pub bare: bool,
    /// A small multiple's category axis whose labels, when they turn, stand upright (−90°) in
    /// every panel, as Desktop draws column panels under Fluent 2.
    pub upright: bool,
    /// Names that follow one another (months, days, years) are left out, one in two or in three kept, before
    /// any is turned: what a phone asks (`fewer_labels`).
    pub fewer: bool,
    /// Names that are turned take the room they need, not the quarter of the chart Power BI Desktop
    /// keeps: what a phone asks (`close_labels`).
    pub close: bool,
}

/// A date bound of a continuous category axis as an OLE serial.
pub(crate) fn date_bound(v: &Value) -> Option<f64> {
    match v {
        Value::String(s) => crate::fmt::iso_serial(s.trim()),
        _ => fin(v).map(|x| {
            if x.abs() > 1e8 {
                x / 86_400_000.0 + 25_569.0
            } else {
                x
            }
        }),
    }
    .filter(|x| x.is_finite() && (-700_000.0..=3_000_000.0).contains(x))
}

fn axis_of(a: &Value) -> Axis {
    Axis {
        show: get(a, "show") != &Value::Bool(false),
        title: get(a, "title") == &Value::Bool(true),
        text: clip(sk(a, "title_text"), 200),
        min: fin(get(a, "min")),
        max: fin(get(a, "max")),
        log: get(a, "log") == &Value::Bool(true),
        units: fin(get(a, "display_units")).filter(|u| *u > 0.0),
        gridlines: get(a, "gridlines") != &Value::Bool(false),
        grid_color: Rgb::from_value(get(a, "gridline_color")),
        grid_width: fin(get(a, "gridline_width")).map(|w| clampf(w as f32, 0.5, 10.0)),
        grid_style: clip(&sk(a, "gridline_style").to_ascii_lowercase(), 20),
        color: Rgb::from_value(get(a, "labels_color")),
        font: font_of(a, false),
        title_color: Rgb::from_value(get(a, "title_color")),
        px: fin(get(a, "font_size")).map(|p| clampf(p as f32, 6.0, 40.0) * PT),
        inner_padding: fin(get(a, "inner_padding")).map(|p| clampf(p as f32 / 100.0, 0.0, 0.9)),
        category_width: fin(get(a, "category_width")).map(|p| clampf(p as f32, 1.0, 500.0)),
        concatenate: get(a, "concatenate").as_bool(),
        max_margin: fin(get(a, "max_margin")).map(|p| clampf(p as f32 / 100.0, 0.05, 0.9)),
        continuous: match sk(a, "axis_type")
            .trim_matches('\'')
            .to_ascii_lowercase()
            .as_str()
        {
            "scalar" | "continuous" => Some(true),
            "categorical" => Some(false),
            _ => None,
        },
        min_date: date_bound(get(a, "min")),
        max_date: date_bound(get(a, "max")),
        shared: None,
        bare: false,
        upright: false,
        fewer: get(a, "fewer_labels") == &Value::Bool(true),
        close: get(a, "close_labels") == &Value::Bool(true),
    }
}

#[derive(Debug, Clone)]
pub struct TitleF {
    pub show: bool,
    pub size: f32,
    pub color: Rgb,
    /// The colour behind the line (`title.background`), when one is set.
    pub background: Option<Rgb>,
    /// A text wider than its line goes on under it (`titleWrap`).
    pub wrap: bool,
    pub align: Align,
    pub font: FontSpec,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct Colors {
    pub def: Option<Rgb>,
    pub by_col: HashMap<usize, Rgb>,
    pub by_val: HashMap<SelKey, Rgb>,
}

impl Colors {
    /// The colour set for the value `x`.
    pub fn of_value(&self, same: TextIdentity, x: &Value) -> Option<Rgb> {
        if self.by_val.is_empty() {
            return None;
        }
        self.by_val.get(&sel_key(same, x)).copied()
    }
}

#[derive(Debug, Clone)]
pub struct ImgRef {
    pub id: String,
    pub w: f32,
    pub h: f32,
}
pub fn img_of(v: &Value) -> Option<ImgRef> {
    let id = sk(v, "id");
    if id.len() < 16 || id.len() > 64 || !id.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) {
        return None;
    }
    let (w, h) = (nk(v, "width", 0.0), nk(v, "height", 0.0));
    let ok = w > 0.0 && h > 0.0 && w <= 1e6 && h <= 1e6;
    Some(ImgRef {
        id: id.to_string(),
        w: if ok { w as f32 } else { 0.0 },
        h: if ok { h as f32 } else { 0.0 },
    })
}
pub fn fit_of(v: &str) -> &'static str {
    match v.to_lowercase().as_str() {
        "fit" => "fit",
        "fill" => "fill",
        _ => "normal",
    }
}
pub fn opacity_of(t: &Value) -> f32 {
    clampf(1.0 - num(t, 0.0) as f32 / 100.0, 0.0, 1.0)
}

#[derive(Debug, Clone)]
pub struct Fmt {
    pub title: TitleF,
    pub sub: TitleF,
    pub divider: (bool, Rgb, f32, String),
    pub bg_show: bool,
    pub bg: Rgb,
    pub bg_alpha: f32,
    pub bg_img: Option<ImgRef>,
    pub bg_fit: &'static str,
    pub border: (bool, Rgb, f32),
    /// The border's width, and the container's shadow, drawn in a report that has a visual
    /// identity ([`crate::identity`]): its offset across and down, its blur, colour and opacity.
    pub border_width: f32,
    pub shadow: Option<(f32, f32, f32, Rgb, f32)>,
    pub labels: Option<bool>,
    pub legend_show: Option<bool>,
    pub legend_pos: String,
    pub legend_title: Option<bool>,
    pub legend_text: String,
    /// The legend's text colour (`legend.labelColor`) when the report sets one.
    pub legend_color: Option<Rgb>,
    /// The legend's text size (`legend.fontSize`, pt, in px) when the report or theme sets one.
    pub legend_px: Option<f32>,
    pub x: Axis,
    pub y: Axis,
    /// The secondary value axis (combo, line and area charts).
    pub y2: Axis,
    pub colors: Colors,
    pub col_styles: HashMap<usize, (Option<Rgb>, Option<Rgb>)>,
    pub lines: Vec<Value>,
    pub sm: Option<(usize, usize, usize)>,
    pub titled: bool,
    /// Container padding (top, bottom, left, right) when the report or theme sets it.
    pub padding: Option<(f32, f32, f32, f32)>,
    /// The snapshot `format` itself, for the renderer formatting keys (labels, lines, card,
    /// gauge, pie: docs/dev/viewer.md "Formatting keys for the renderer").
    pub raw: Value,
    /// The visual's drill hierarchy (`drill` in the snapshot, `Null` without one).
    pub drill: Value,
    /// The visual's own filters that hold a condition (its `filters` cards whose `type` is not
    /// `none`): the count on a Fluent 2 table's Filter button.
    pub filters: usize,
    /// The fields the visual is sorted by (its `sort`): the count on a Fluent 2 table's Sort button.
    pub sorts: usize,
}

pub const NO_TITLE: [&str; 15] = [
    "bmnav",
    "decomp",
    "card",
    "cardNew",
    "multiRow",
    "text",
    "shape",
    "image",
    "button",
    "nav",
    "slicer",
    "slicerList",
    "slicerTiles",
    "slicerText",
    "table",
];
pub const NO_BG: [&str; 5] = ["shape", "image", "button", "nav", "bmnav"];

/// The settings of `format` that name a data column by `column`, in lists.
const BY_COLUMN: [&str; 5] = [
    "series_colors",
    "column_styles",
    "reference_lines",
    "series_labels",
    "series_lines",
];

/// The format of `v` when its data has hidden fields, which [`dataset`] drops: its settings by data
/// column moved with the columns, those of a hidden one left out. `None` without a hidden field.
fn moved_format(v: &Value) -> Option<Value> {
    let columns = arr(get(get(v, "data"), "columns"));
    let hidden = |c: &Value| get(c, "hidden") == &Value::Bool(true);
    if !columns.iter().take(MAX_FIELDS).any(hidden) {
        return None;
    }
    let mut next = 0usize;
    let places: Vec<Option<usize>> = columns
        .iter()
        .take(MAX_FIELDS)
        .map(|c| {
            (!hidden(c)).then(|| {
                next += 1;
                next - 1
            })
        })
        .collect();
    // whether the setting stays, its column at its new place
    let keep = |e: &mut Value| -> bool {
        let Some(c) = get(e, "column").as_u64().and_then(|c| usize::try_from(c).ok()) else {
            return true;
        };
        let to = places.get(c).copied().flatten();
        if let (Some(to), Some(o)) = (to, e.as_object_mut()) {
            o.insert("column".into(), Value::from(to));
        }
        to.is_some()
    };
    let mut f = get(v, "format").clone();
    for k in BY_COLUMN {
        if let Some(l) = f.get_mut(k).and_then(Value::as_array_mut) {
            l.retain_mut(keep);
        }
    }
    if f.get_mut("small_multiples").is_some_and(|m| !keep(m))
        && let Some(o) = f.as_object_mut()
    {
        o.remove("small_multiples");
    }
    Some(f)
}

pub fn vis_format(v: &Value, kind: &str, ctx: &Ctx<'_>) -> Fmt {
    let moved = moved_format(v);
    let f = moved.as_ref().unwrap_or(get(v, "format"));
    let (t, b, bo, lg, sub, dv) = (
        get(f, "title"),
        get(f, "background"),
        get(f, "border"),
        get(f, "legend"),
        get(f, "subtitle"),
        get(f, "divider"),
    );
    let dl = get(f, "data_labels");
    let mut colors = Colors::default();
    for c in arr(get(f, "series_colors")).iter().take(5_000) {
        let Some(col) = Rgb::from_value(get(c, "color")) else {
            continue;
        };
        if c.get("value").is_some() {
            colors.by_val.insert(sel_key(ctx.identity, get(c, "value")), col);
        } else if let Some(i) = get(c, "column").as_u64() {
            colors.by_col.insert(i as usize, col);
        } else {
            colors.def = Some(col);
        }
    }
    let mut col_styles = HashMap::new();
    for c in arr(get(f, "column_styles")).iter().take(200) {
        if let Some(i) = get(c, "column").as_u64() {
            col_styles.insert(
                i as usize,
                (Rgb::from_value(get(c, "bg")), Rgb::from_value(get(c, "fg"))),
            );
        }
    }
    let sm = get(f, "small_multiples");
    let is_matrix_no_title = kind == "matrix";
    let title_show = match get(t, "show") {
        Value::Bool(b) => *b,
        _ => !NO_TITLE.contains(&kind) && !is_matrix_no_title,
    };
    let dstyle = sk(dv, "style").to_lowercase();
    let mut fmt = Fmt {
        title: TitleF {
            show: title_show,
            size: match (fin(get(t, "font_size")), fin(get(&ctx.title_class, "font_size"))) {
                (Some(x), _) | (None, Some(x)) => clampf(x as f32, 5.0, 72.0) * PT,
                (None, None) if ctx.classic => CLASSIC_TITLE_PX,
                (None, None) => 14.0,
            },
            color: Rgb::from_value(get(t, "color"))
                .or_else(|| Rgb::from_value(get(&ctx.title_class, "color")))
                .unwrap_or(ctx.classic_ink(ctx.classes.fg, CLASSIC_TITLE, ctx.fg)),
            background: Rgb::from_value(get(t, "background")),
            wrap: get(t, "wrap") == &Value::Bool(true),
            align: align_of(sk(t, "alignment")),
            font: {
                let mut f = font_of(t, true);
                if f.family.is_none() && !sk(&ctx.title_class, "font_face").is_empty() {
                    f.family = Some(safe_font(sk(&ctx.title_class, "font_face")));
                }
                if ctx.classic && f.weight.is_none() {
                    f.weight = Some(400);
                }
                f
            },
            text: String::new(),
        },
        sub: TitleF {
            show: get(sub, "show") == &Value::Bool(true),
            size: clampf(nk(sub, "font_size", 10.0) as f32, 5.0, 72.0) * PT,
            color: Rgb::from_value(get(sub, "color")).unwrap_or(ctx.muted),
            background: None,
            wrap: get(sub, "wrap") == &Value::Bool(true),
            align: align_of(sk(sub, "alignment")),
            font: font_of(sub, false),
            text: clip(sk(sub, "text"), 300),
        },
        divider: (
            get(dv, "show") == &Value::Bool(true),
            Rgb::from_value(get(dv, "color")).unwrap_or(if ctx.fluent2 && !ctx.classic {
                FLUENT2_DIVIDER
            } else {
                ctx.grid
            }),
            clampf(nk(dv, "width", 1.0) as f32, 1.0, 12.0),
            if dstyle == "dashed" || dstyle == "dotted" {
                dstyle
            } else {
                "solid".into()
            },
        ),
        bg_show: match get(b, "show") {
            Value::Bool(x) => *x,
            _ => !NO_BG.contains(&kind),
        },
        bg: Rgb::from_value(get(b, "color")).unwrap_or(ctx.bg),
        bg_alpha: 1.0 - clampf(nk(b, "transparency", 0.0) as f32, 0.0, 100.0) / 100.0,
        bg_img: img_of(get(b, "image")),
        bg_fit: fit_of(sk(b, "image_fit")),
        border: (
            get(bo, "show") == &Value::Bool(true),
            Rgb::from_value(get(bo, "color")).unwrap_or(ctx.grid),
            clampf(nk(bo, "radius", 0.0) as f32, 0.0, 400.0),
        ),
        border_width: clampf(nk(bo, "width", 1.0) as f32, 0.0, 20.0),
        shadow: Some(get(f, "shadow"))
            .filter(|s| ctx.styled && get(s, "show") == &Value::Bool(true))
            .map(|s| {
                let (far, turn) = (nk(s, "distance", 0.0), nk(s, "angle", 45.0).to_radians());
                let far = if far.is_finite() {
                    far.clamp(0.0, 60.0)
                } else {
                    0.0
                };
                (
                    (far * turn.cos()) as f32,
                    (far * turn.sin()) as f32,
                    clampf(nk(s, "blur", 0.0) as f32, 0.0, 60.0),
                    Rgb::from_value(get(s, "color")).unwrap_or(Rgb(0, 0, 0)),
                    1.0 - clampf(nk(s, "transparency", 0.0) as f32, 0.0, 100.0) / 100.0,
                )
            }),
        labels: match dl {
            Value::Bool(x) => Some(*x),
            Value::Object(o) => o.get("show").and_then(Value::as_bool),
            _ => None,
        },
        legend_show: get(lg, "show").as_bool(),
        legend_pos: sk(lg, "position").to_lowercase(),
        legend_title: get(lg, "title").as_bool(),
        legend_text: clip(sk(lg, "title_text"), 200),
        legend_color: Rgb::from_value(get(lg, "labels_color")),
        legend_px: fin(get(lg, "font_size")).map(|p| clampf(p as f32, 6.0, 40.0) * PT),
        x: axis_of(get(f, "x_axis")),
        y: axis_of(get(f, "y_axis")),
        y2: axis_of(get(f, "y2_axis")),
        colors,
        col_styles,
        lines: arr(get(f, "reference_lines"))
            .iter()
            .filter(|l| l.is_object())
            .take(20)
            .cloned()
            .collect(),
        sm: get(sm, "column").as_u64().map(|c| {
            (
                c as usize,
                clampf(nk(sm, "rows", 0.0) as f32, 0.0, 6.0) as usize,
                clampf(nk(sm, "columns", 0.0) as f32, 0.0, 6.0) as usize,
            )
        }),
        titled: false,
        raw: f.clone(),
        drill: get(v, "drill").clone(),
        filters: arr(get(v, "filters"))
            .iter()
            .filter(|c| get(c, "type").as_str().is_some_and(|t| t != "none"))
            .count(),
        sorts: arr(get(v, "sort")).len(),
        padding: {
            let p = get(f, "padding");
            p.is_object().then(|| {
                let side = |k: &str| clampf(nk(p, k, 0.0) as f32, 0.0, 200.0);
                (side("top"), side("bottom"), side("left"), side("right"))
            })
        },
    };
    visual_styles(&mut fmt, get(get(v, "data"), "visual_styles"));
    // Fluent 2: no value-axis gridlines while that axis is off, unless the report turns them on
    // (Power BI Desktop 2.161.732.0, docs/dev/render.md "The value axis")
    let grid = get(get(f, "y_axis"), "gridlines");
    let grid_on = grid == &Value::Bool(true) || get(grid, "show") == &Value::Bool(true);
    if ctx.fluent2 && !ctx.classic && !fmt.y.show && !grid_on {
        fmt.y.gridlines = false;
    }
    fmt
}

/// The whole-visual conditional formats the producer evaluated (`data.visual_styles`: a title
/// from a field, the title's, subtitle's, background's and border's colours, the axes' label
/// and title colours, the legend's, a gauge's target and callout and a KPI's indicator, goal and
/// status colours by rule) over the visual's static format.
fn visual_styles(f: &mut Fmt, s: &Value) {
    if !s.is_object() {
        return;
    }
    let color = |k: &str| Rgb::from_value(get(s, k));
    if let Some(c) = color("category_axis_color") {
        f.x.color = Some(c);
    }
    if let Some(c) = color("category_title_color") {
        f.x.title_color = Some(c);
    }
    if let Some(c) = color("value_axis_color") {
        f.y.color = Some(c);
    }
    if let Some(c) = color("value_title_color") {
        f.y.title_color = Some(c);
    }
    if let Some(c) = color("legend_color") {
        f.legend_color = Some(c);
    }
    // the gauge's and KPI's colours live in the snapshot `format` the bodies read (`raw`)
    let patches: [(&str, &[&str]); 14] = [
        ("target_color", &["gauge", "target_color"]),
        ("target_label_color", &["gauge", "target_label", "color"]),
        ("callout_color", &["gauge", "callout", "color"]),
        ("indicator_color", &["kpi", "color"]),
        ("goal_color", &["kpi", "goal_color"]),
        ("distance_color", &["kpi", "distance_color"]),
        ("good_color", &["kpi", "good_color"]),
        ("neutral_color", &["kpi", "neutral_color"]),
        ("bad_color", &["kpi", "bad_color"]),
        ("card_value_color", &["card", "value", "color"]),
        ("card_label_color", &["card", "label", "color"]),
        ("card_fill_color", &["card", "fill", "color"]),
        ("card_outline_color", &["card", "outline", "color"]),
        ("card_bar_color", &["card", "accent_bar", "color"]),
    ];
    for (key, path) in patches {
        if let Some(c) = get(s, key).as_str().filter(|_| color(key).is_some()) {
            set_path(&mut f.raw, path, Value::String(c.to_string()));
        }
    }
    let text = |k: &str| Some(sk(s, k)).filter(|t| !t.is_empty()).map(|t| clip(t, 300));
    if let Some(t) = text("title_text") {
        f.title.text = t;
    }
    if let Some(t) = text("subtitle_text") {
        f.sub.text = t;
    }
    if let Some(c) = Rgb::from_value(get(s, "title_color")) {
        f.title.color = c;
    }
    if let Some(c) = Rgb::from_value(get(s, "title_background")) {
        f.title.background = Some(c);
    }
    if let Some(c) = Rgb::from_value(get(s, "subtitle_color")) {
        f.sub.color = c;
    }
    if let Some(c) = Rgb::from_value(get(s, "visual_background")) {
        f.bg = c;
    }
    if let Some(c) = Rgb::from_value(get(s, "border_color")) {
        f.border.1 = c;
    }
}

/// Sets `path` in `v` (objects made where missing; a non-object on the way is replaced).
pub(crate) fn set_path(v: &mut Value, path: &[&str], x: Value) {
    let Some((last, head)) = path.split_last() else {
        return;
    };
    let mut at = v;
    for k in head {
        if !at.is_object() {
            *at = Value::Object(serde_json::Map::new());
        }
        let Some(o) = at.as_object_mut() else {
            return;
        };
        at = o
            .entry((*k).to_string())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
    }
    if !at.is_object() {
        *at = Value::Object(serde_json::Map::new());
    }
    if let Some(o) = at.as_object_mut() {
        o.insert((*last).to_string(), x);
    }
}

/// The title Power BI shows when the visual has none ("Sales by Region"), in the model
/// culture's language (Desktop writes it in its UI language).
pub fn auto_title(v: &Value, loc: &crate::fmt::Locale) -> String {
    let (head, by) = auto_title_parts(v, loc);
    match (head.is_empty(), by.is_empty()) {
        (_, true) => head,
        (true, false) => by,
        (false, false) => format!("{head} {by}"),
    }
}

/// The automatic title split where its categories start: `("Sales", "by Region")`, the second
/// empty when there is no "by" part. A title of categories only is the first part.
pub fn auto_title_parts(v: &Value, loc: &crate::fmt::Locale) -> (String, String) {
    let lang = loc.tag.to_ascii_lowercase();
    let (and, by_w) = match lang.split(['-', '_']).next().unwrap_or("en") {
        "fr" => (" et ", " par "),
        "de" => (" und ", " nach "),
        "es" => (" y ", " por "),
        "it" => (" e ", " per "),
        "nl" => (" en ", " per "),
        "pt" => (" e ", " por "),
        _ => (" and ", " by "),
    };
    // the producer's title (translated captions, Desktop's phrasing) when it gives one; it is in
    // Desktop's UI language, which may not be the model culture's: the first "by" word of any
    // language it is written in splits it
    if let Some(t) = v.get("auto_title").and_then(Value::as_str) {
        let words = [by_w, " by ", " par ", " nach ", " por ", " per "];
        let cut = words
            .iter()
            .filter_map(|w| t.find(w).map(|i| (i, *w)))
            .min_by_key(|(i, _)| *i);
        return match cut {
            Some((i, w)) => (
                t.get(..i).unwrap_or(t).to_string(),
                format!(
                    "{}{}",
                    w.trim_start(),
                    t.get(i.saturating_add(w.len())..).unwrap_or("")
                ),
            ),
            None => (t.to_string(), String::new()),
        };
    }
    let fs: Vec<&Value> = arr(get(v, "fields"))
        .iter()
        .filter(|f| f.is_object())
        .take(40)
        .collect();
    let by = |rcs: &[Rc]| -> Vec<String> {
        fs.iter()
            .filter(|f| rcs.contains(&role_class(sk(f, "role"))))
            .map(|f| field_label(f))
            .collect()
    };
    let vals = by(&[Rc::Val, Rc::Y2, Rc::Goal, Rc::Min, Rc::Max]);
    let cats = by(&[Rc::Cat, Rc::Leg, Rc::Col]);
    if vals.is_empty() {
        return (
            cats.iter().take(3).cloned().collect::<Vec<_>>().join(", "),
            String::new(),
        );
    }
    let head = vals.iter().take(3).cloned().collect::<Vec<_>>().join(and);
    if cats.is_empty() {
        return (head, String::new());
    }
    let tail = match cats.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{}{and}{last}", rest.join(", ")),
        _ => cats.concat(),
    };
    (head, format!("{}{tail}", by_w.trim_start()))
}

// --- chart data ------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Series {
    pub name: String,
    pub col: Col,
    pub vals: Vec<Option<f64>>,
    pub y2: bool,
    pub raw: Value,
    pub j: Option<usize>,
    pub pts: Vec<Option<Rgb>>,
    /// Conditional data label colour of each category (`labels.color` by rule).
    pub lpts: Vec<Option<Rgb>>,
    /// The format of each category's value, when it has one of its own ([`CellFormats`]).
    pub fmts: Vec<Option<Arc<str>>>,
    pub color: Rgb,
    pub base: Option<Vec<f64>>,
    /// The highlighted part of each category (`data.highlights`), when the visual is highlighted.
    pub hvals: Option<Vec<Option<f64>>>,
    /// Error bar bounds per category, (upper, lower); empty without error bars.
    pub err: Vec<(Option<f64>, Option<f64>)>,
    /// The expected range of each category (`data.anomalies`); empty without.
    pub est: Vec<Option<crate::anomaly::Expected>>,
    /// The values of its analysis lines, from every row (`data.lines`); `None`: the points held
    /// give them.
    pub lines: Option<crate::lines::Lines>,
    /// How the tooltip writes those bounds; `None`: not there.
    pub(crate) err_tip: Option<crate::error_text::BoundFormat>,
    /// The data column the values come from: `j`, or a legend's value column (every legend
    /// series shares it, and so the error bars set on it).
    pub src: Option<usize>,
}

impl Series {
    /// Color of category `i` (conditional or per-category first).
    pub fn ptc(&self, i: usize) -> Rgb {
        self.pts.get(i).copied().flatten().unwrap_or(self.color)
    }

    /// How the value of category `i` displays.
    pub fn cf(&self, i: usize) -> ColFmt {
        self.col.cf_as(self.fmts.get(i).and_then(Option::as_ref))
    }

    /// A row's value, whose own format is `f`, is about to be added to category `i`: its format,
    /// or none once several rows are added up there.
    fn set_format(&mut self, i: usize, f: Option<&Arc<str>>) {
        if f.is_none() && self.fmts.len() <= i {
            return;
        }
        let first = self.vals.get(i).copied().flatten().is_none();
        if self.fmts.len() <= i {
            self.fmts.resize(i + 1, None);
        }
        if let Some(slot) = self.fmts.get_mut(i) {
            *slot = f.filter(|_| first).cloned();
        }
    }
}

/// The groups of a pie, a donut, a funnel, a treemap or a ribbon chart past those it is given (`data.rest`): one part, or a
/// category with a row for each series.
#[derive(Debug, Clone, Default)]
pub struct Rest {
    /// How many rows it stands for, when it is one part and they are counted.
    pub of: Option<usize>,
    /// Its rows have a member of the legend.
    pub by_series: bool,
    pub rows: Vec<Vec<Value>>,
    /// The lit part of each row.
    pub hl: Option<Vec<Vec<Value>>>,
}

impl Rest {
    fn of(d: &Value) -> Option<Rest> {
        let r = d.get("rest")?;
        let rows = |k: &str| -> Option<Vec<Vec<Value>>> {
            let rows = r.get(k)?.as_array()?.iter().take(MAX_DETAILS);
            Some(rows.filter_map(Value::as_array).cloned().collect())
        };
        let by_series = get(r, "axis").is_u64();
        let of = get(r, "rows").as_u64().and_then(|n| usize::try_from(n).ok());
        Some(Rest {
            of: of.filter(|_| !by_series),
            by_series,
            rows: rows("data").filter(|rows| !rows.is_empty())?,
            hl: rows("highlights"),
        })
    }

    /// Its name: "Other (4,000)".
    fn name(&self, ctx: &Ctx<'_>) -> String {
        let other = ctx.t("other", "Other");
        match self.of {
            Some(n) => format!("{other} ({})", ctx.loc.number(n as f64, 0, 0, true)),
            None => other,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ChartData {
    /// The category that is the others ([`Rest`]), the last one: no data point is one of its marks.
    pub rest: Option<usize>,
    pub cats: Vec<String>,
    pub raw: Vec<Value>,
    pub series: Vec<Series>,
    pub cat_name: String,
    pub legend_name: String,
    pub truncated: bool,
    /// The category column holds dates (a continuous axis in Desktop).
    pub cat_date: bool,
    /// The `data.columns` index of the category and of the legend.
    pub ci: Option<usize>,
    pub li: Option<usize>,
    /// Further category columns (an axis expanded down a level: Desktop's concatenated labels)
    /// and their values, per category.
    pub more: Vec<usize>,
    pub raw_more: Vec<Vec<Value>>,
    /// With such columns, each category's name at every level, the top one first.
    pub parts: Vec<Vec<String>>,
    /// Of a window of the categories: where the first of `cats` stands in the whole result, and
    /// how many categories that result has.
    pub among: Option<(usize, usize)>,
}

impl ChartData {
    /// Leaves out the infinite values: no share of a whole is told with one.
    pub(crate) fn only_finite(&mut self) {
        let finite = |x: &mut Option<f64>| *x = x.filter(|x| x.is_finite());
        for s in &mut self.series {
            s.vals.iter_mut().for_each(finite);
            s.hvals.iter_mut().flatten().for_each(finite);
        }
    }
}

pub const BLANK: &str = "(Blank)";

/// Items laid out from the reader's first one at least (a chart shows fewer).
const LAID_OUT: usize = 1_000;

/// Where a window of a chart's items (categories, a waterfall's steps), those of `held` among
/// `all`, is laid out for the reader at item `want`: the place of the first item laid out, the
/// blank ones before the window's and how many are laid out in all. Blank ones stand where the
/// reader is and the window is not; the rest of the whole result is only counted. A window far
/// from the reader comes after them, out of sight: its values still give the value axis.
pub(crate) fn laid_out(held: std::ops::Range<usize>, all: usize, want: usize) -> (usize, usize, usize) {
    let near = want.min(all.saturating_sub(LAID_OUT));
    let end = near.saturating_add(LAID_OUT).min(all);
    if end < held.start || held.end < near {
        let blank = end.saturating_sub(near);
        return (near, blank, blank.saturating_add(held.len()));
    }
    let start = held.start.min(near);
    (
        start,
        held.start.saturating_sub(start),
        held.end.max(end).saturating_sub(start),
    )
}

/// Most series a chart draws: a stack that left some out would be too low without a word.
/// BIcraft's limit.
pub(crate) const MAX_SERIES: usize = 60;

/// Most members of the Details well that a pie or a donut draws, a slice each: as many as the rows a visual is given
/// at first, since the shares are of what is drawn (G1193). BIcraft's limit.
pub(crate) const MAX_DETAILS: usize = 1000;

/// How many series past the `most` it draws a chart of `ds` leaves out: the legend's values, over the
/// whole result when a window says them, else the value fields.
pub(crate) fn series_left(ds: &Dataset, most: usize) -> usize {
    let legend = ds.cols.iter().position(|c| c.rc == Rc::Leg);
    let n = match legend {
        Some(l) => {
            let named = ds.whole_series().chain(&ds.legend);
            let given = ds.rows.iter().chain(ds.rest_by_series()).filter_map(|r| r.get(l));
            let all: std::collections::HashSet<String> = named.chain(given).map(key_of).collect();
            all.len()
        }
        None => ds.cols.iter().filter(|c| c.rc == Rc::Val).count(),
    };
    n.saturating_sub(most)
}

/// The largest value a chart draws: far past any amount, and near enough for the arithmetic of an axis.
const MOST_DRAWN: f64 = 1e21;

fn add_to(a: &mut Vec<Option<f64>>, i: usize, x: &Value) {
    if a.len() <= i {
        a.resize(i + 1, None);
    }
    let drawn = |x: f64| {
        if x.is_infinite() {
            x
        } else {
            x.clamp(-MOST_DRAWN, MOST_DRAWN)
        }
    };
    if let (Some(x), Some(slot)) = (amount(x), a.get_mut(i)) {
        *slot = Some(slot.unwrap_or(0.0) + drawn(x));
    }
}

/// Categories × series. A legend splits the first value column into series. A window of the
/// categories read past the snapshot's (`data.categories`, #35) gives those it holds and, blank
/// and without values, those not read yet around the reader's position, not every one of the
/// whole result ([`ChartData::among`]).
///
/// An infinite value is none here: a share, an area or a place of it cannot be told. What draws on
/// an axis reads [`plot_data`].
pub fn chart_data(ds: &Dataset, ctx: &Ctx<'_>, f: Option<&Fmt>, max_cats: usize) -> ChartData {
    let mut cd = plot_data(ds, ctx, f, max_cats);
    cd.only_finite();
    cd
}

/// [`chart_data`] with the infinite values, which a scale takes to the end of its axis.
pub(crate) fn plot_data(ds: &Dataset, ctx: &Ctx<'_>, f: Option<&Fmt>, max_cats: usize) -> ChartData {
    chart_data_of(ds, ctx, f, max_cats, ds.cats.as_ref())
}

/// [`chart_data`] with the categories of window `window` placed among all of them; `None`: the
/// categories the data gives, from the first.
pub(crate) fn chart_data_of(
    ds: &Dataset,
    ctx: &Ctx<'_>,
    f: Option<&Fmt>,
    max_cats: usize,
    window: Option<&CatWindow>,
) -> ChartData {
    chart_data_within(ds, ctx, f, (max_cats, MAX_SERIES), window)
}

/// [`chart_data`] of a pie or a donut: a series for each of its details.
pub(crate) fn pie_data(ds: &Dataset, ctx: &Ctx<'_>, f: Option<&Fmt>, max_cats: usize) -> ChartData {
    let mut cd = chart_data_within(ds, ctx, f, (max_cats, MAX_DETAILS), ds.cats.as_ref());
    cd.only_finite();
    cd
}

/// [`chart_data_of`], of so many categories and series at most.
fn chart_data_within(
    ds: &Dataset,
    ctx: &Ctx<'_>,
    f: Option<&Fmt>,
    (max_cats, max_series): (usize, usize),
    window: Option<&CatWindow>,
) -> ChartData {
    let (cols, rows) = (&ds.cols, &ds.rows);
    // a window's categories, among blank ones where the reader is
    let laid = window.map(|w| {
        let held = w.offset.saturating_sub(w.lead)..w.offset.saturating_add(w.count);
        laid_out(held, w.all, ctx.scrolled_to())
    });
    let max_cats = laid.map_or(max_cats, |(_, _, n)| n);
    let is_n: Vec<bool> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| is_num_col(c, rows, i))
        .collect();
    let isn = |i: usize| is_n.get(i).copied().unwrap_or(false);
    let ci = cols.iter().position(|c| c.rc == Rc::Cat).or_else(|| {
        cols.iter()
            .enumerate()
            .position(|(i, c)| !isn(i) && c.rc != Rc::Leg && c.rc != Rc::Tip && c.rc != Rc::Col)
    });
    let li = cols
        .iter()
        .enumerate()
        .position(|(i, c)| c.rc == Rc::Leg && Some(i) != ci);
    // an axis expanded down a level: every displayed level groups the categories
    let more: Vec<usize> = match ci {
        Some(c0) if cols.get(c0).is_some_and(|c| c.rc == Rc::Cat) => cols
            .iter()
            .enumerate()
            .filter(|(i, c)| *i != c0 && c.rc == Rc::Cat)
            .map(|(i, _)| i)
            .collect(),
        _ => Vec::new(),
    };
    let vi: Vec<usize> = (0..cols.len())
        .filter(|&i| {
            isn(i)
                && Some(i) != ci
                && Some(i) != li
                && cols
                    .get(i)
                    .is_some_and(|c| matches!(c.rc, Rc::Val | Rc::Y2 | Rc::None))
        })
        .collect();
    let mut cd = ChartData {
        truncated: ds.truncated,
        ..ChartData::default()
    };
    let mut at: HashMap<String, usize> = HashMap::new();
    if let (Some(w), Some((start, before, _))) = (window, laid) {
        cd.among = Some((start, w.all));
        cd.cats = vec![String::new(); before];
        cd.raw = vec![Value::Null; before];
        cd.raw_more = vec![Vec::new(); before];
        cd.parts = vec![Vec::new(); before];
    }
    let ci_col = ci.and_then(|i| cols.get(i));
    let cat_key = |r: &[Value]| -> String {
        let of = |i: &usize| key_of(r.get(*i).unwrap_or(&Value::Null));
        let first = ci.map_or_else(|| key_of(&Value::Null), |i| of(&i));
        let keys = std::iter::once(first).chain(more.iter().map(of));
        keys.collect::<Vec<_>>().join("{1}")
    };
    let mut cat_of = |r: &Vec<Value>, cd: &mut ChartData| -> Option<usize> {
        let x = ci.and_then(|i| r.get(i)).cloned().unwrap_or(Value::Null);
        let xs: Vec<Value> = more
            .iter()
            .map(|j| r.get(*j).cloned().unwrap_or(Value::Null))
            .collect();
        let k = cat_key(r);
        if let Some(i) = at.get(&k) {
            return Some(*i);
        }
        if cd.cats.len() >= max_cats {
            cd.truncated = true;
            return None;
        }
        let i = cd.cats.len();
        at.insert(k, i);
        let label = match ci_col {
            // first-of-month dates read as months, like Desktop's date axis ("Jan 2025")
            Some(c)
                if c.is_date()
                    && x.as_str()
                        .is_some_and(|s| s.get(8..10) == Some("01") && crate::fmt::is_iso_date(s)) =>
            {
                let s = x.as_str().unwrap_or("");
                let m: usize = s.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(1);
                format!(
                    "{} {}",
                    month_name(m.saturating_sub(1), &ctx.loc),
                    s.get(0..4).unwrap_or("")
                )
            }
            Some(c) => {
                let t = fmt_cell(&x, Some(&c.cf()), &ctx.loc, false);
                if t.is_empty() { ctx.blank() } else { t }
            }
            None => String::new(),
        };
        let label = if xs.is_empty() {
            label
        } else {
            let mut parts = vec![label];
            for (j, y) in more.iter().zip(&xs) {
                let t = fmt_cell(y, cols.get(*j).map(Col::cf).as_ref(), &ctx.loc, false);
                parts.push(if t.is_empty() { ctx.blank() } else { t });
            }
            let label = parts.join(" ");
            cd.parts.push(parts);
            label
        };
        cd.raw_more.push(xs);
        cd.raw.push(x);
        cd.cats.push(label);
        Some(i)
    };
    let v1: Vec<usize> = vi
        .iter()
        .copied()
        .filter(|i| cols.get(*i).is_some_and(|c| c.rc != Rc::Y2))
        .collect();
    let mut series: Vec<Series> = Vec::new();
    let mk = |name: String, col: &Col, y2: bool, raw: Value, j: Option<usize>| Series {
        name,
        col: col.clone(),
        vals: Vec::new(),
        y2,
        raw,
        j,
        pts: Vec::new(),
        lpts: Vec::new(),
        fmts: Vec::new(),
        color: DEFAULT_COLORS[0],
        base: None,
        hvals: None,
        err: Vec::new(),
        est: Vec::new(),
        lines: None,
        err_tip: None,
        src: j,
    };
    // the highlighted part of each row's values (`data.highlights`), as the viewer's `ds.hl`
    let hl = |k: usize, j: usize| -> Option<&Value> {
        ds.hl
            .as_ref()
            .map(|h| h.get(k).and_then(|r| r.get(j)).unwrap_or(&Value::Null))
    };
    if let (Some(li), Some(&v0)) = (li, v1.first()) {
        let mut s_at: HashMap<String, usize> = HashMap::new();
        let mut over = false;
        let mut add = |lv: &Value, series: &mut Vec<Series>| -> Option<usize> {
            let k = key_of(lv);
            if let Some(s) = s_at.get(&k) {
                return Some(*s);
            }
            if s_at.len() >= max_series {
                over = true;
                return None;
            }
            let (lc, vc) = (cols.get(li)?, cols.get(v0)?);
            let t = fmt_cell(lv, Some(&lc.cf()), &ctx.loc, false);
            series.push(mk(
                if t.is_empty() { ctx.blank() } else { t },
                vc,
                false,
                lv.clone(),
                None,
            ));
            s_at.insert(k, series.len() - 1);
            Some(series.len() - 1)
        };
        // a window's series are the whole result's, in the same order whatever it holds
        for lv in ds.whole_series().chain(&ds.legend) {
            add(lv, &mut series);
        }
        for (ri, r) in rows.iter().enumerate() {
            let Some(i) = cat_of(r, &mut cd) else { continue };
            let lv = r.get(li).cloned().unwrap_or(Value::Null);
            let Some(si) = add(&lv, &mut series) else {
                continue;
            };
            if let Some(s) = series.get_mut(si) {
                s.src = Some(v0);
                s.set_format(i, ds.fmts.get(ri, v0));
                add_to(&mut s.vals, i, r.get(v0).unwrap_or(&Value::Null));
                if let Some(h) = hl(ri, v0) {
                    add_to(s.hvals.get_or_insert_with(Vec::new), i, h);
                }
                // the error bars of the legend's value: this row's bounds, at the series' point
                if let Some(e) = ds.errs.iter().find(|e| e.column == v0) {
                    if s.err.len() <= i {
                        s.err.resize(i + 1, (None, None));
                    }
                    if let Some(slot) = s.err.get_mut(i) {
                        *slot = (
                            e.upper.get(ri).copied().flatten(),
                            e.lower.get(ri).copied().flatten(),
                        );
                    }
                }
            }
        }
        // (a series of none but the others has a value in their category alone)
        for lv in ds.rest_by_series().filter_map(|r| r.get(li)) {
            if let Some(s) = add(lv, &mut series).and_then(|si| series.get_mut(si)) {
                s.src.get_or_insert(v0);
            }
        }
        cd.truncated |= over;
        series.sort_by(|a, b| cmp_col(ctx.order, cols.get(li), &a.raw, &b.raw));
        let extra: Vec<usize> = vi
            .iter()
            .copied()
            .filter(|i| cols.get(*i).is_some_and(|c| c.rc == Rc::Y2))
            .take(max_series)
            .collect();
        for j in extra {
            let Some(c) = cols.get(j) else { continue };
            let mut s = mk(c.name.clone(), c, true, Value::Null, Some(j));
            // on the axis alone: the engine's value of each category, not its rows' (below)
            if ds.wider().is_some() || ds.no_wider(j) {
                series.push(s);
                continue;
            }
            let mut n: Vec<usize> = Vec::new();
            // the line's error bars: its bounds summed over the legend's rows, as its value is
            let bounds = ds.errs.iter().find(|e| e.column == j);
            // per category: (sum, rows) of the upper and the lower bounds
            let mut sums: Vec<[(f64, usize); 2]> = Vec::new();
            for (ri, r) in rows.iter().enumerate() {
                let Some(i) = cat_of(r, &mut cd) else { continue };
                let x = r.get(j).unwrap_or(&Value::Null);
                if amount(x).is_some() {
                    s.set_format(i, ds.fmts.get(ri, j));
                    add_to(&mut s.vals, i, x);
                    if n.len() <= i {
                        n.resize(i + 1, 0);
                    }
                    if let Some(k) = n.get_mut(i) {
                        *k += 1;
                    }
                    if let Some(e) = bounds {
                        if sums.len() <= i {
                            sums.resize(i + 1, [(0.0, 0); 2]);
                        }
                        if let Some(slot) = sums.get_mut(i) {
                            for (k, b) in [e.upper.get(ri), e.lower.get(ri)].into_iter().enumerate() {
                                if let (Some(sl), Some(b)) = (slot.get_mut(k), b.copied().flatten()) {
                                    *sl = (sl.0 + b, sl.1 + 1);
                                }
                            }
                        }
                    }
                }
            }
            // a bound shows only where every row of the category has it
            s.err = sums
                .iter()
                .enumerate()
                .map(|(i, [u, d])| {
                    let rows_at = n.get(i).copied().unwrap_or(0);
                    let whole = |b: &(f64, usize)| (b.1 > 0 && b.1 == rows_at).then_some(b.0);
                    (whole(u), whole(d))
                })
                .collect();
            if fmt_parts(&c.fmt).pct {
                let k = |i: usize| n.get(i).copied().unwrap_or(1).max(1) as f64;
                for (i, x) in s.vals.iter_mut().enumerate() {
                    if let Some(v) = x {
                        *v /= k(i);
                    }
                }
                for (i, (u, d)) in s.err.iter_mut().enumerate() {
                    *u = u.map(|v| v / k(i));
                    *d = d.map(|v| v / k(i));
                }
            }
            series.push(s);
        }
    } else {
        series = vi
            .iter()
            .take(max_series)
            .filter_map(|&j| {
                cols.get(j)
                    .map(|c| mk(c.name.clone(), c, c.rc == Rc::Y2, Value::Null, Some(j)))
            })
            .collect();
        for (k, r) in rows.iter().enumerate() {
            let Some(i) = cat_of(r, &mut cd) else { continue };
            for s in &mut series {
                let j = s.j.unwrap_or(0);
                s.set_format(i, ds.fmts.get(k, j));
                add_to(&mut s.vals, i, r.get(j).unwrap_or(&Value::Null));
                if let Some(h) = hl(k, j) {
                    add_to(s.hvals.get_or_insert_with(Vec::new), i, h);
                }
                if let Some((_, rows)) = ds.analytics.anomalies.as_ref().filter(|(c, _)| *c == j) {
                    if s.est.len() <= i {
                        s.est.resize(i + 1, None);
                    }
                    if let Some(slot) = s.est.get_mut(i) {
                        *slot = rows.get(k).copied().flatten();
                    }
                }
                // the error bars of this series: the bounds of the category's row
                if let Some(e) = ds.errs.iter().find(|e| e.column == j) {
                    if s.err.len() <= i {
                        s.err.resize(i + 1, (None, None));
                    }
                    if let Some(slot) = s.err.get_mut(i) {
                        *slot = (
                            e.upper.get(k).copied().flatten(),
                            e.lower.get(k).copied().flatten(),
                        );
                    }
                }
                if let Some(c) = ds.styles.get(&(k, j)).and_then(|c| c.fill) {
                    if s.pts.len() <= i {
                        s.pts.resize(i + 1, None);
                    }
                    if let Some(p) = s.pts.get_mut(i) {
                        *p = Some(c);
                    }
                }
                if let Some(c) = ds.styles.get(&(k, j)).and_then(|c| c.label) {
                    if s.lpts.len() <= i {
                        s.lpts.resize(i + 1, None);
                    }
                    if let Some(p) = s.lpts.get_mut(i) {
                        *p = Some(c);
                    }
                }
            }
        }
    }
    // what the engine evaluated for the whole category: a line beside a legend, a waterfall's columns
    // with a breakdown
    let broken = cols.iter().any(|c| c.role.eq_ignore_ascii_case("breakdown"));
    for s in series
        .iter_mut()
        .filter(|s| if li.is_some() { s.y2 } else { broken })
    {
        let Some(j) = s.j else { continue };
        for r in ds.line_hl.iter().flatten().filter(|_| s.y2) {
            if let Some(i) = at.get(&cat_key(r)).copied() {
                let lit = s.hvals.get_or_insert_with(Vec::new);
                add_to(lit, i, r.get(j).unwrap_or(&Value::Null));
            }
        }
        if ds.no_wider(j) {
            s.vals.clear();
            s.err.clear();
        } else if let Some(l) = ds.wider() {
            (s.vals, s.fmts, s.err) = (Vec::new(), Vec::new(), Vec::new());
            let bars = l.errs.iter().find(|e| e.column == j);
            for (k, r) in l.data.iter().enumerate() {
                let Some(i) = at.get(&cat_key(r)).copied() else {
                    continue;
                };
                s.set_format(i, l.fmts.get(k, j));
                add_to(&mut s.vals, i, r.get(j).unwrap_or(&Value::Null));
                if let Some(e) = bars {
                    if s.err.len() <= i {
                        s.err.resize(i + 1, (None, None));
                    }
                    if let Some(slot) = s.err.get_mut(i) {
                        let bound = |b: &[Option<f64>]| b.get(k).copied().flatten();
                        *slot = (bound(&e.upper), bound(&e.lower));
                    }
                }
            }
        }
    }
    // a window: the categories laid out after it are blank too
    if max_cats > cd.cats.len() && laid.is_some() {
        cd.cats.resize(max_cats, String::new());
        cd.raw.resize(max_cats, Value::Null);
        cd.raw_more.resize(max_cats, Vec::new());
    }
    let n = cd.cats.len();
    // (infinities of both signs have no sum)
    let told = |x: &mut Option<f64>| *x = x.filter(|x| !x.is_nan());
    for s in &mut series {
        s.vals.iter_mut().for_each(told);
        s.hvals.iter_mut().flatten().for_each(told);
        s.vals.resize(n, None);
        if !s.err.is_empty() {
            s.err.resize(n, (None, None));
        }
        if ds.hl.is_some() {
            s.hvals.get_or_insert_with(Vec::new).resize(n, None);
        }
    }
    let colors = f.map(|f| &f.colors);
    let m = series.len();
    for (i, s) in series.iter_mut().enumerate() {
        let mut c = None;
        if let Some(cs) = colors {
            c = if li.is_some() && !s.y2 {
                cs.of_value(ctx.identity, &s.raw)
            } else {
                s.j.and_then(|j| cs.by_col.get(&j).copied())
            };
            if c.is_none() && (m == 1 || i == 0) {
                c = cs.def;
            }
        }
        s.color = c.unwrap_or_else(|| ctx.color(i));
        s.err_tip = f
            .and_then(|f| {
                f.lines.iter().find(|l| {
                    sk(l, "kind") == "error_bars"
                        && get(l, "column").as_u64().and_then(|c| usize::try_from(c).ok()) == s.src
                })
            })
            .filter(|l| !s.err.is_empty() && get(l, "tooltip") != &Value::Bool(false))
            .map(|l| crate::error_text::BoundFormat::of(sk(l, "tooltip_format")));
    }
    if let Some(cs) = colors
        && !cs.by_val.is_empty()
        && ci.is_some()
        && li.is_none()
        && m == 1
        && let Some(s) = series.first_mut()
    {
        s.pts.resize(n, None);
        for (i, x) in cd.raw.iter().enumerate() {
            if let (Some(c), Some(p)) = (cs.of_value(ctx.identity, x), s.pts.get_mut(i))
                && p.is_none()
            {
                *p = Some(c);
            }
        }
    }
    // the colour of one category's data label, in a chart of a single series
    if let Some(f) = f
        && ci.is_some()
        && li.is_none()
        && m == 1
        && let Some(s) = series.first_mut()
    {
        for e in arr(get(&f.raw, "series_labels")).iter().take(200) {
            let (Some(v), Some(c)) = (e.get("value"), Rgb::from_value(get(e, "color"))) else {
                continue;
            };
            let key = sel_key(ctx.identity, v);
            s.lpts.resize(n, None);
            for (x, p) in cd.raw.iter().zip(&mut s.lpts) {
                if p.is_none() && sel_key(ctx.identity, x) == key {
                    *p = Some(c);
                }
            }
        }
    }
    cd.cat_date = more.is_empty() && ci.and_then(|i| cols.get(i)).is_some_and(Col::is_date);
    if let Some(rest) = ds.rest.as_ref().filter(|_| ci.is_some() && laid.is_none()) {
        add_rest(rest, (&mut cd, &mut series), (li, more.len()), ctx);
    }
    cd.more = more;
    cd.cat_name = ci
        .and_then(|i| cols.get(i))
        .map(|c| c.name.clone())
        .unwrap_or_default();
    cd.legend_name = li
        .and_then(|i| cols.get(i))
        .map(|c| c.name.clone())
        .unwrap_or_default();
    cd.ci = ci;
    cd.li = li;
    // lines made without the categories the axis' ends leave out, when it has some
    let cut = f.is_some_and(|f| crate::timeaxis::has_ends(&cd, cols, f));
    for s in &mut series {
        let legend = (li.is_some() && !s.y2).then_some(&s.raw);
        s.lines = ds
            .analytics
            .lines
            .iter()
            .find(|l| l.is_of(s.j, legend) && l.clipped == cut)
            .cloned();
    }
    cd.series = series;
    cd
}

/// Adds to a chart the category that the others are, `li` the column of its legend and `more` how many columns its categories have
/// past the first.
fn add_rest(
    rest: &Rest,
    (cd, series): (&mut ChartData, &mut [Series]),
    (li, more): (Option<usize>, usize),
    ctx: &Ctx<'_>,
) {
    let n = cd.cats.len();
    let name = rest.name(ctx);
    cd.rest = Some(n);
    cd.cats.push(name.clone());
    cd.raw.push(Value::Null);
    if more > 0 {
        cd.raw_more.push(vec![Value::Null; more]);
        cd.parts.push(vec![name]);
    }
    for (k, s) in series.iter_mut().enumerate() {
        let of_series = |r: &&Vec<Value>| {
            !rest.by_series
                || li
                    .and_then(|i| r.get(i))
                    .is_some_and(|x| key_of(x) == key_of(&s.raw))
        };
        let at = rest.rows.iter().position(|r| of_series(&r));
        // (one part of a pie with details, whose slices are its first series')
        let at = at.filter(|_| rest.by_series || li.is_none() || k == 0);
        let value = |rows: &[Vec<Value>]| {
            let x = rows.get(at?)?.get(s.src?).and_then(amount);
            x.filter(|x| !x.is_nan())
        };
        let (v, lit) = (value(&rest.rows), rest.hl.as_deref().and_then(value));
        s.vals.resize(n, None);
        s.vals.push(v);
        if let Some(h) = &mut s.hvals {
            h.resize(n, None);
            h.push(lit);
        }
        if !s.err.is_empty() {
            s.err.resize(n + 1, (None, None));
        }
        // (of no member's colour)
        if !rest.by_series {
            s.pts.resize(n, None);
            s.pts.push(Some(ctx.muted));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn chart_data_groups_by_legend() {
        let fonts = FontBook::bundled_only();
        let snap = json!({});
        let ctx = Ctx::new(&snap, &fonts, None);
        let v = json!({"fields": [], "data": {"status": "ok",
            "columns": [{"name": "Cat", "role": "Category", "data_type": "string"},
                        {"name": "Leg", "role": "Series", "data_type": "string"},
                        {"name": "Val", "role": "Y", "kind": "measure"}],
            "rows": [["a", "x", 1], ["a", "y", 2], ["b", "x", 3]]}});
        let ds = dataset(&v, &ctx);
        let cd = chart_data(&ds, &ctx, None, 60);
        assert_eq!(cd.cats, vec!["a", "b"]);
        assert_eq!(cd.series.len(), 2);
        assert_eq!(cd.series[0].vals, vec![Some(1.0), Some(3.0)]);
        assert_eq!(cd.series[1].vals, vec![Some(2.0), None]);
    }

    /// A legend lists its values in the order of the model's language (G250), whatever culture
    /// the numbers are drawn in.
    #[test]
    fn a_legend_follows_the_models_language() {
        let fonts = FontBook::bundled_only();
        for (culture, want) in [
            (Some("fr-FR"), ["cote", "côte", "coté"]),
            (Some("en-US"), ["cote", "coté", "côte"]),
            (None, ["cote", "coté", "côte"]),
        ] {
            let snap = json!({"model": {"culture": culture}});
            let ctx = Ctx::new(&snap, &fonts, Some("de-DE"));
            let v = json!({"fields": [], "data": {"status": "ok",
                "columns": [{"name": "Cat", "role": "Category", "data_type": "string"},
                            {"name": "Leg", "role": "Series", "data_type": "string"},
                            {"name": "Val", "role": "Y", "kind": "measure"}],
                "rows": [["a", "coté", 1], ["a", "côte", 2], ["b", "cote", 3]]}});
            let cd = chart_data(&dataset(&v, &ctx), &ctx, None, 60);
            let got: Vec<&str> = cd.series.iter().map(|s| s.name.as_str()).collect();
            assert_eq!(got, want, "{culture:?}");
        }
    }

    /// A hidden field (a visual calculation's input) is in the data but not drawn.
    #[test]
    fn hidden_columns_are_dropped() {
        let fonts = FontBook::bundled_only();
        let snap = json!({});
        let ctx = Ctx::new(&snap, &fonts, None);
        let v = json!({"fields": [], "data": {"status": "ok",
            "columns": [{"name": "Cat", "role": "Category", "data_type": "string"},
                        {"name": "Val", "role": "Y", "kind": "measure", "hidden": true},
                        {"name": "Run", "role": "Y", "kind": "visual_calculation"}],
            "rows": [["a", 1, 1], ["b", 3, 4]],
            "totals": [null, 4, 4]}});
        let ds = dataset(&v, &ctx);
        assert_eq!(ds.cols.len(), 2);
        assert_eq!(
            ds.rows,
            vec![vec![json!("a"), json!(1)], vec![json!("b"), json!(4)]]
        );
        assert_eq!(ds.totals, Some(vec![Value::Null, json!(4)]));
        let cd = chart_data(&ds, &ctx, None, 60);
        assert_eq!(cd.series.len(), 1);
        assert_eq!(cd.series[0].vals, vec![Some(1.0), Some(4.0)]);
    }
}
