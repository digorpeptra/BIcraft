//! Value styles on the model (docs/formats/value-styles.md, docs/gaps.md G152): an ordered list
//! of rules kept on a column, each a condition on the column's value and a style (colours and an
//! icon), read and written as the column's `BIcraft_ValueStyles` annotation.
//!
//! Role: edit column colour value
//!
//! The annotation's value is JSON:
//!
//! ```json
//! {"version": 1, "auto": true,
//!  "rules": [{"when": {"equals": ["West", "East"]}, "style": {"color": "#118DFF"}},
//!            {"when": {"gte": 100, "lt": 200}, "style": {"background": "#E8F1FB"}},
//!            {"when": {"blank": true}, "style": {"color": {"theme": 3}}}],
//!  "fallback": {"color": "#C8C6C4"},
//!  "applied": [...]}
//! ```
//!
//! - `when`, by the column's type: `{blank: true}` (any type); `{equals: value | [values],
//!   ignore_case?}` (text, numbers, dates as `YYYY-MM-DD[Thh:mm:ss]`, booleans);
//!   `{starts_with | contains: text, ignore_case?}` (text); `{gt | gte?, lt | lte?}` (numbers,
//!   dates: an interval with open or closed bounds, or a threshold). A blank value matches only
//!   `blank` (and the fallback).
//! - `style`: `color` (charts' data colours; in tables and matrices the cell background when the
//!   style has no `background`), `background`, `font_color` (table and matrix cells), `icon` (a
//!   Lucide name or `{name, color?}`, in table cells before the value; its colour defaults to
//!   `color` when the style has a `background` (else `color` is the cell's background), then
//!   `font_color`, then the theme's foreground), `image` (an https URL, or a PNG or SVG `data:` URL in
//!   the forms Desktop draws; tables and matrices). A colour is `#RRGGBB` or `{theme: n}`, the theme's
//!   n-th data colour (a chart's data colour refers to it; a generated measure gives its value,
//!   rewritten when the theme changes). Unknown style keys are kept when read, so a newer
//!   BIcraft's styles survive an older one.
//! - The first rule whose condition holds gives the style; `fallback` styles every other value.
//! - `auto` (default true): the rules are applied to the report when they change and when a
//!   visual gets the column. `applied` keeps the last rule sets written to the report (at most
//!   [`MAX_APPLIED`]): a colour one of them gave is BIcraft's own and may be replaced; any other is
//!   the author's (`value_styles_apply.rs`).

use bicraft_daxlang::text_literal;
use bicraft_model::{Column, DataType};
use serde_json::{Map, Value, json};

use crate::preview::cased;
use crate::visual_props::is_color;

/// The column annotation that holds the value styles.
pub(crate) const ANNOTATION: &str = "BIcraft_ValueStyles";
/// The annotation BIcraft puts on the measures it generates for value styles:
/// `{"table", "column", "attribute", "lineage_tag"?}` (the column's lineage tag, which a rename
/// keeps).
pub(crate) const GENERATED: &str = "BIcraft_ValueStylesOf";
/// Most rules of one column.
pub(crate) const MAX_RULES: usize = 200;
/// Most values of one `equals` condition.
const MAX_EQUALS: usize = 1_000;
/// Longest text of a condition.
const MAX_TEXT: usize = 1_000;
/// Rule sets kept in `applied`.
pub(crate) const MAX_APPLIED: usize = 4;
/// Largest theme colour number.
const MAX_THEME: u64 = 64;
/// The style attributes BIcraft knows.
pub(crate) const STYLE_KEYS: &[&str] = &["color", "background", "font_color", "icon", "image"];

/// The column's kind of values, from its data type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Text,
    Number,
    Date,
    Bool,
}

impl Kind {
    pub(crate) fn of(c: &Column) -> Option<Kind> {
        match c.data_type {
            DataType::String => Some(Kind::Text),
            DataType::Int64 | DataType::Double | DataType::Decimal => Some(Kind::Number),
            DataType::DateTime => Some(Kind::Date),
            DataType::Boolean => Some(Kind::Bool),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Number => "number",
            Kind::Date => "date",
            Kind::Bool => "true/false",
        }
    }
}

/// One value of a condition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Scalar {
    Text(String),
    Num(f64),
    /// `YYYY-MM-DDThh:mm:ss`
    Date(String),
    Bool(bool),
}

/// A condition on a column value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Cond {
    Blank,
    Equals {
        values: Vec<Scalar>,
        ignore_case: bool,
    },
    StartsWith {
        text: String,
        ignore_case: bool,
    },
    Contains {
        text: String,
        ignore_case: bool,
    },
    /// Bounds: the value and whether it is included.
    Range {
        low: Option<(Scalar, bool)>,
        high: Option<(Scalar, bool)>,
    },
}

/// A colour of a style.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Color {
    Hex(String),
    /// The theme's n-th data colour (1 is the first).
    Theme(u64),
}

/// One rule: a condition and a style (the style's JSON, kept whole).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Rule {
    pub when: Cond,
    pub style: Map<String, Value>,
}

/// A rule set: the rules and the fallback.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct RuleSet {
    pub rules: Vec<Rule>,
    pub fallback: Option<Map<String, Value>>,
}

/// A column's value styles.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Styles {
    pub set: RuleSet,
    pub auto: bool,
    pub applied: Vec<RuleSet>,
}

// ---------------------------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------------------------

/// `YYYY-MM-DD` or `YYYY-MM-DDThh:mm:ss[.fff]` (a trailing `Z` is dropped), as
/// `YYYY-MM-DDThh:mm:ss[.fff]`, a fraction of zeros left out; the digits are checked, the calendar is not.
pub(crate) fn date_text(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('Z');
    let (s, fraction) = s.split_once('.').unwrap_or((s, ""));
    let fraction = fraction.trim_end_matches('0');
    if fraction.len() > 7 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (d, t) = match s.split_once(['T', ' ']) {
        Some((d, t)) => (d, t),
        None => (s, "00:00:00"),
    };
    let dp: Vec<&str> = d.split('-').collect();
    let tp: Vec<&str> = t.split(':').collect();
    let digits = |x: &str, n: usize| x.len() == n && x.chars().all(|c| c.is_ascii_digit());
    let ok = matches!(dp.as_slice(), [y, m, dd] if digits(y, 4) && digits(m, 2) && digits(dd, 2))
        && matches!(tp.as_slice(), [h, mi] | [h, mi, _] if digits(h, 2) && digits(mi, 2))
        && tp.get(2).is_none_or(|x| digits(x, 2));
    if !ok {
        return None;
    }
    let num = |x: Option<&&str>| x.and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let (mo, day, h, mi, sec) = (
        num(dp.get(1)),
        num(dp.get(2)),
        num(tp.first()),
        num(tp.get(1)),
        num(tp.get(2)),
    );
    if !(1..=12).contains(&mo) || !(1..=31).contains(&day) || h > 23 || mi > 59 || sec > 59 {
        return None;
    }
    let mut out = format!("{d}T{h:02}:{mi:02}:{sec:02}");
    if !fraction.is_empty() {
        // (the texts of moments compare as the moments do)
        out.push('.');
        out.push_str(fraction);
    }
    Some(out)
}

fn scalar(v: &Value, kind: Kind, what: &str) -> Result<Scalar, String> {
    let bad = || format!("{what}: {v} is not a {} value (the column's type)", kind.name());
    match (kind, v) {
        (Kind::Text, Value::String(s)) => {
            if s.chars().count() > MAX_TEXT {
                return Err(format!("{what}: a text longer than {MAX_TEXT} characters"));
            }
            Ok(Scalar::Text(s.clone()))
        }
        (Kind::Number, Value::Number(n)) => n
            .as_f64()
            .filter(|x| x.is_finite())
            .map(Scalar::Num)
            .ok_or_else(bad),
        (Kind::Date, Value::String(s)) => date_text(s)
            .map(Scalar::Date)
            .ok_or_else(|| format!("{what}: `{s}` is not a date (YYYY-MM-DD or YYYY-MM-DDThh:mm:ss)")),
        (Kind::Bool, Value::Bool(b)) => Ok(Scalar::Bool(*b)),
        _ => Err(bad()),
    }
}

fn ignore_case(o: &Map<String, Value>, what: &str) -> Result<bool, String> {
    match o.get("ignore_case") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("{what}.ignore_case must be true or false")),
    }
}

fn check_keys(o: &Map<String, Value>, allowed: &[&str], what: &str) -> Result<(), String> {
    match o.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(format!(
            "{what}: unknown key `{k}` (expected {})",
            allowed.join(", ")
        )),
        None => Ok(()),
    }
}

/// A `when` object for a column of `kind`.
pub(crate) fn parse_cond(v: &Value, kind: Kind, what: &str) -> Result<Cond, String> {
    let o = v
        .as_object()
        .ok_or_else(|| format!("{what} must be an object such as {{\"equals\": \"West\"}}"))?;
    if o.get("blank").is_some() {
        check_keys(o, &["blank"], what)?;
        return match o.get("blank") {
            Some(Value::Bool(true)) => Ok(Cond::Blank),
            _ => Err(format!("{what}.blank must be true")),
        };
    }
    if let Some(e) = o.get("equals") {
        check_keys(o, &["equals", "ignore_case"], what)?;
        let list: Vec<&Value> = match e {
            Value::Array(a) => a.iter().collect(),
            one => vec![one],
        };
        if list.is_empty() {
            return Err(format!("{what}.equals lists no value"));
        }
        if list.len() > MAX_EQUALS {
            return Err(format!("{what}.equals lists more than {MAX_EQUALS} values"));
        }
        let values = list
            .into_iter()
            .map(|x| scalar(x, kind, &format!("{what}.equals")))
            .collect::<Result<Vec<_>, _>>()?;
        let ic = ignore_case(o, what)?;
        if ic && kind != Kind::Text {
            return Err(format!("{what}.ignore_case is for text columns"));
        }
        return Ok(Cond::Equals {
            values,
            ignore_case: ic,
        });
    }
    for key in ["starts_with", "contains"] {
        if let Some(t) = o.get(key) {
            check_keys(o, &[key, "ignore_case"], what)?;
            if kind != Kind::Text {
                return Err(format!(
                    "{what}.{key} is for text columns (this one holds {} values)",
                    kind.name()
                ));
            }
            let Scalar::Text(text) = scalar(t, Kind::Text, &format!("{what}.{key}"))? else {
                return Err(format!("{what}.{key} must be a text"));
            };
            if text.is_empty() {
                return Err(format!("{what}.{key} must not be empty"));
            }
            let ignore_case = ignore_case(o, what)?;
            return Ok(if key == "starts_with" {
                Cond::StartsWith { text, ignore_case }
            } else {
                Cond::Contains { text, ignore_case }
            });
        }
    }
    check_keys(o, &["gt", "gte", "lt", "lte"], what)?;
    if !matches!(kind, Kind::Number | Kind::Date) {
        return Err(format!(
            "{what}: an interval (gt, gte, lt, lte) is for number and date columns; use blank, \
             equals{} here",
            if kind == Kind::Text {
                ", starts_with or contains"
            } else {
                ""
            }
        ));
    }
    let bound = |a: &str, b: &str| -> Result<Option<(Scalar, bool)>, String> {
        match (o.get(a), o.get(b)) {
            (Some(_), Some(_)) => Err(format!("{what}: give {a} or {b}, not both")),
            (Some(x), None) => Ok(Some((scalar(x, kind, &format!("{what}.{a}"))?, false))),
            (None, Some(x)) => Ok(Some((scalar(x, kind, &format!("{what}.{b}"))?, true))),
            (None, None) => Ok(None),
        }
    };
    let low = bound("gt", "gte")?;
    let high = bound("lt", "lte")?;
    if low.is_none() && high.is_none() {
        return Err(format!(
            "{what} states no condition: blank, equals, starts_with, contains, or gt/gte/lt/lte"
        ));
    }
    Ok(Cond::Range { low, high })
}

/// A colour of a style: `#RRGGBB` or `{theme: n}`.
pub(crate) fn parse_color(v: &Value, what: &str) -> Result<Color, String> {
    match v {
        Value::String(s) if is_color(s) && s.len() == 7 => Ok(Color::Hex(s.to_ascii_uppercase())),
        Value::Object(o) => {
            check_keys(o, &["theme"], what)?;
            match o.get("theme").and_then(Value::as_u64) {
                Some(n) if (1..=MAX_THEME).contains(&n) => Ok(Color::Theme(n)),
                _ => Err(format!(
                    "{what}.theme must be the number of a theme data colour, 1 to {MAX_THEME}"
                )),
            }
        }
        _ => Err(format!(
            "{what} must be a colour \"#RRGGBB\" or {{\"theme\": n}} (the theme's n-th data colour)"
        )),
    }
}

/// A style object: its known keys are checked (an unknown key is an error, so a typo is not
/// silently dropped).
fn parse_style(v: &Value, what: &str) -> Result<Map<String, Value>, String> {
    let o = v
        .as_object()
        .ok_or_else(|| format!("{what} must be an object such as {{\"color\": \"#118DFF\"}}"))?;
    if let Some(k) = o.keys().find(|k| !STYLE_KEYS.contains(&k.as_str())) {
        let later = matches!(k.as_str(), "label" | "marker");
        return Err(if later {
            format!(
                "{what}.{k} is not supported yet (this version applies {})",
                STYLE_KEYS.join(", ")
            )
        } else {
            format!("{what}: unknown style `{k}` (expected {})", STYLE_KEYS.join(", "))
        });
    }
    if o.is_empty() {
        return Err(format!("{what} sets no style ({})", STYLE_KEYS.join(", ")));
    }
    let mut out = Map::new();
    for (k, c) in o {
        let v = if k == "icon" {
            parse_icon(c, &format!("{what}.icon"))?
        } else if k == "image" {
            json!(parse_image(c, &format!("{what}.image"))?)
        } else {
            color_json(&parse_color(c, &format!("{what}.{k}"))?)
        };
        out.insert(k.clone(), v);
    }
    Ok(out)
}

/// An icon style: a Lucide name, or `{name, color?}`; stored as `{name, color?}` with Lucide's
/// own spelling of the name.
fn parse_icon(v: &Value, what: &str) -> Result<Value, String> {
    let (name, color) = match v {
        Value::String(s) => (s.as_str(), None),
        Value::Object(o) => {
            check_keys(o, &["name", "color"], what)?;
            let name = o
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{what}.name must be a Lucide icon name"))?;
            let color = match o.get("color") {
                None | Some(Value::Null) => None,
                Some(c) => Some(parse_color(c, &format!("{what}.color"))?),
            };
            (name, color)
        }
        _ => {
            return Err(format!(
                "{what} must be a Lucide icon name or {{\"name\", \"color\"?}}"
            ));
        }
    };
    let icon = crate::icons::icon_named(name).map_err(|e| format!("{what}: {e}"))?;
    let mut out = Map::new();
    out.insert("name".into(), json!(icon.name));
    if let Some(c) = color {
        out.insert("color".into(), color_json(&c));
    }
    Ok(Value::Object(out))
}

/// The icon of a style and its colour: the icon's own; else the style's `color` when the style
/// has a `background` (a style without one paints the cell with `color`, and an icon in that
/// colour would not show); else `font_color`; else the theme's foreground (`Color::Theme(0)`,
/// resolved as swatch 1).
pub(crate) fn icon_of(style: &Map<String, Value>) -> Option<(&'static bicraft_lucide::Icon, Color)> {
    let o = style.get("icon")?.as_object()?;
    let icon = bicraft_lucide::get(o.get("name")?.as_str()?)?;
    let parse = |c: &Value| parse_color(c, "colour").ok();
    let color = o
        .get("color")
        .and_then(parse)
        .or_else(|| {
            style
                .get("background")
                .and_then(|_| style.get("color"))
                .and_then(parse)
        })
        .or_else(|| style.get("font_color").and_then(parse))
        .unwrap_or(Color::Theme(0));
    Some((icon, color))
}

/// Longest image URL a style holds (an image cell is drawn small; the URL is a DAX string in the
/// generated measure, once per rule).
pub(crate) const MAX_IMAGE_URL: usize = 32 << 10;

/// A style's `image`: an `https://` (or `http://`) URL, as Microsoft Learn documents for the
/// Image URL category, or a `data:` URL in a form Desktop 2.160 drew ("What Desktop draws" in
/// docs/formats/value-styles.md): `data:image/png;base64,` or `data:image/svg+xml;utf8,`.
fn parse_image(v: &Value, what: &str) -> Result<String, String> {
    let url = v
        .as_str()
        .ok_or_else(|| {
            format!(
                "{what} must be an image URL: https://…, data:image/png;base64,… or data:image/svg+xml;utf8,…"
            )
        })?
        .trim();
    if url.len() > MAX_IMAGE_URL {
        return Err(format!(
            "{what} is {} bytes; at most {MAX_IMAGE_URL} (a small PNG or SVG: an image cell is drawn small)",
            url.len()
        ));
    }
    if url.is_empty() || url.chars().any(char::is_control) {
        return Err(format!("{what} must be one line of text, not empty"));
    }
    let lower = url
        .get(..url.len().min(32))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Ok(url.to_string());
    }
    if let Some(data) = url
        .get(22..)
        .filter(|_| lower.starts_with("data:image/png;base64,"))
    {
        let bytes = bicraft_env::encode::unbase64(data)
            .ok_or_else(|| format!("{what}: the PNG's base64 text is not valid"))?;
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(format!("{what}: the data is not a PNG image"));
        }
        return Ok(url.to_string());
    }
    if lower.starts_with("data:image/svg+xml;utf8,") {
        if url.contains('"') {
            return Err(format!(
                "{what}: a double quote must be written %22 (or the SVG's attributes put in single quotes)"
            ));
        }
        return Ok(url.to_string());
    }
    if lower.starts_with("data:image/svg+xml;base64,") {
        return Err(format!(
            "{what}: Power BI Desktop 2.160 draws no base64 SVG; give it as data:image/svg+xml;utf8,… (# written %23)"
        ));
    }
    if lower.starts_with("data:") {
        return Err(format!(
            "{what}: only PNG (data:image/png;base64,…) and SVG (data:image/svg+xml;utf8,…) data URLs were seen drawn by Power BI Desktop"
        ));
    }
    Err(format!(
        "{what} must be an image URL: https://…, data:image/png;base64,… or data:image/svg+xml;utf8,…"
    ))
}

/// Longest SVG data URL an icon gives.
const MAX_ICON_URL: usize = 16 << 10;

/// The icon drawn in `hex` as a `data:image/svg+xml;utf8,` URL, the form Desktop 2.160 drew in
/// table cells (docs/formats/value-styles.md, "What Desktop draws"): attributes in single quotes
/// (the URL goes in a DAX string), `%` and `#` percent-encoded, line breaks removed.
pub(crate) fn icon_url(icon: &bicraft_lucide::Icon, hex: &str) -> Option<String> {
    let svg = icon.styled(hex, 2.0, None)?;
    let flat: String = svg
        .split(['\n', '\r'])
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
        .replace('"', "'")
        .replace('%', "%25")
        .replace('#', "%23");
    let url = format!("data:image/svg+xml;utf8,{flat}");
    (url.len() <= MAX_ICON_URL).then_some(url)
}

pub(crate) fn color_json(c: &Color) -> Value {
    match c {
        Color::Hex(h) => json!(h),
        Color::Theme(n) => json!({"theme": n}),
    }
}

/// A rule set from `{rules, fallback?}` for a column of `kind`, checked.
pub(crate) fn parse_set(o: &Map<String, Value>, kind: Kind, what: &str) -> Result<RuleSet, String> {
    let rules = match o.get("rules") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.iter().collect(),
        Some(_) => return Err(format!("{what}.rules must be a list")),
    };
    if rules.len() > MAX_RULES {
        return Err(format!("{what}.rules: more than {MAX_RULES} rules"));
    }
    let mut set = RuleSet::default();
    for (i, r) in rules.into_iter().enumerate() {
        let w = format!("{what}.rules[{i}]");
        let ro = r
            .as_object()
            .ok_or_else(|| format!("{w} must be {{when, style}}"))?;
        check_keys(ro, &["when", "style"], &w)?;
        let when = parse_cond(
            ro.get("when").ok_or_else(|| format!("{w}.when is missing"))?,
            kind,
            &format!("{w}.when"),
        )?;
        let style = parse_style(
            ro.get("style").ok_or_else(|| format!("{w}.style is missing"))?,
            &format!("{w}.style"),
        )?;
        set.rules.push(Rule { when, style });
    }
    set.fallback = match o.get("fallback") {
        None | Some(Value::Null) => None,
        Some(f) => Some(parse_style(f, &format!("{what}.fallback"))?),
    };
    let images: usize = set
        .rules
        .iter()
        .map(|r| &r.style)
        .chain(&set.fallback)
        .filter_map(|s| s.get("image").and_then(Value::as_str))
        .map(str::len)
        .sum();
    if images > MAX_IMAGES_TOTAL {
        return Err(format!(
            "{what}: the images take {images} bytes; at most {MAX_IMAGES_TOTAL} for one column (the generated measure holds them all)"
        ));
    }
    Ok(set)
}

/// Most bytes of image URLs in one column's rules.
const MAX_IMAGES_TOTAL: usize = 256 << 10;

/// The `styles` parameter of `column.set_value_styles`: `{rules, fallback?, auto?}`.
pub(crate) fn parse_param(v: &Value, kind: Kind) -> Result<(RuleSet, bool), String> {
    let o = v
        .as_object()
        .ok_or("`styles` must be {rules, fallback?, auto?} (null removes them)")?;
    check_keys(o, &["rules", "fallback", "auto"], "styles")?;
    let auto = match o.get("auto") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("styles.auto must be true or false".into()),
    };
    let set = parse_set(o, kind, "styles")?;
    if set.rules.is_empty() && set.fallback.is_none() {
        return Err("styles has no rule and no fallback (pass null to remove the value styles)".into());
    }
    Ok((set, auto))
}

/// Reads the annotation of a column (lenient: what cannot be read is dropped; `None` when there
/// is none, or it is not JSON).
pub(crate) fn read(c: &Column) -> Option<Styles> {
    let kind = Kind::of(c)?;
    let text = &c.annotations.iter().find(|a| a.name == ANNOTATION)?.value;
    let doc: Value = serde_json::from_str(text).ok()?;
    let o = doc.as_object()?;
    let set = read_set(o, kind);
    let auto = o.get("auto").and_then(Value::as_bool).unwrap_or(true);
    let applied = o
        .get("applied")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_APPLIED)
        .filter_map(|x| x.as_object().map(|x| read_set(x, kind)))
        .collect();
    Some(Styles { set, auto, applied })
}

/// A rule set read leniently: rules that cannot be read are skipped, unknown style keys kept.
fn read_set(o: &Map<String, Value>, kind: Kind) -> RuleSet {
    let mut set = RuleSet::default();
    for r in o
        .get("rules")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_RULES)
    {
        let (Some(when), Some(style)) = (
            r.get("when").and_then(|w| parse_cond(w, kind, "when").ok()),
            r.get("style").and_then(Value::as_object),
        ) else {
            continue;
        };
        set.rules.push(Rule {
            when,
            style: style.clone(),
        });
    }
    set.fallback = o.get("fallback").and_then(Value::as_object).cloned();
    set
}

// ---------------------------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------------------------

fn scalar_json(s: &Scalar) -> Value {
    match s {
        Scalar::Text(t) => json!(t),
        Scalar::Num(n) => crate::visual_props::num_json(*n),
        Scalar::Date(d) => json!(d.strip_suffix("T00:00:00").unwrap_or(d)),
        Scalar::Bool(b) => json!(b),
    }
}

pub(crate) fn cond_json(c: &Cond) -> Value {
    let mut o = Map::new();
    let ic = |o: &mut Map<String, Value>, b: bool| {
        if b {
            o.insert("ignore_case".into(), json!(true));
        }
    };
    match c {
        Cond::Blank => {
            o.insert("blank".into(), json!(true));
        }
        Cond::Equals { values, ignore_case } => {
            let v = match values.as_slice() {
                [one] => scalar_json(one),
                many => Value::Array(many.iter().map(scalar_json).collect()),
            };
            o.insert("equals".into(), v);
            ic(&mut o, *ignore_case);
        }
        Cond::StartsWith { text, ignore_case } => {
            o.insert("starts_with".into(), json!(text));
            ic(&mut o, *ignore_case);
        }
        Cond::Contains { text, ignore_case } => {
            o.insert("contains".into(), json!(text));
            ic(&mut o, *ignore_case);
        }
        Cond::Range { low, high } => {
            if let Some((v, inc)) = low {
                o.insert(if *inc { "gte" } else { "gt" }.into(), scalar_json(v));
            }
            if let Some((v, inc)) = high {
                o.insert(if *inc { "lte" } else { "lt" }.into(), scalar_json(v));
            }
        }
    }
    Value::Object(o)
}

pub(crate) fn set_json(set: &RuleSet) -> Map<String, Value> {
    let mut o = Map::new();
    o.insert(
        "rules".into(),
        Value::Array(
            set.rules
                .iter()
                .map(|r| json!({"when": cond_json(&r.when), "style": r.style}))
                .collect(),
        ),
    );
    if let Some(f) = &set.fallback {
        o.insert("fallback".into(), Value::Object(f.clone()));
    }
    o
}

/// The annotation's value.
pub(crate) fn to_text(st: &Styles) -> String {
    let mut o = Map::new();
    o.insert("version".into(), json!(1));
    o.insert("auto".into(), json!(st.auto));
    o.extend(set_json(&st.set));
    if !st.applied.is_empty() {
        o.insert(
            "applied".into(),
            Value::Array(st.applied.iter().map(|s| Value::Object(set_json(s))).collect()),
        );
    }
    Value::Object(o).to_string()
}

/// `st` with `set` recorded as applied (newest first, without duplicates, at most
/// [`MAX_APPLIED`]).
pub(crate) fn record_applied(st: &mut Styles) {
    let set = st.set.clone();
    st.applied.retain(|x| *x != set);
    st.applied.insert(0, set);
    st.applied.truncate(MAX_APPLIED);
}

// ---------------------------------------------------------------------------------------------
// Matching
// ---------------------------------------------------------------------------------------------

/// A column value (as the data preview gives it: `null`, text, number, ISO date text, bool) as a
/// [`Scalar`] of `kind`; `None` for a blank or a value of another type.
pub(crate) fn value_scalar(v: &Value, kind: Kind) -> Option<Scalar> {
    match (kind, v) {
        (Kind::Text, Value::String(s)) => Some(Scalar::Text(s.clone())),
        (Kind::Text, Value::Number(n)) => Some(Scalar::Text(n.to_string())),
        (Kind::Number, Value::Number(n)) => n.as_f64().map(Scalar::Num),
        (Kind::Date, Value::String(s)) => date_text(s).map(Scalar::Date),
        (Kind::Bool, Value::Bool(b)) => Some(Scalar::Bool(*b)),
        _ => None,
    }
}

/// Whether text `a` meets text `b`, letter for letter or, when the case is ignored, as the generated measure
/// compares them ([`dax_cond`]): by DAX's `=`.
fn same_text(a: &str, b: &str, ignore_case: bool) -> bool {
    a == b || (ignore_case && bicraft_collation::desktop::equal(a, b))
}

fn order(a: &Scalar, b: &Scalar) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Scalar::Num(x), Scalar::Num(y)) => x.partial_cmp(y),
        (Scalar::Date(x), Scalar::Date(y)) => Some(x.cmp(y)),
        _ => None,
    }
}

/// Whether `value` (`None`: blank) meets `c`.
pub(crate) fn matches(c: &Cond, value: Option<&Scalar>) -> bool {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let Some(v) = value else {
        return matches!(c, Cond::Blank);
    };
    match c {
        Cond::Blank => false,
        Cond::Equals { values, ignore_case } => values.iter().any(|x| match (x, v) {
            (Scalar::Text(a), Scalar::Text(b)) => same_text(a, b, *ignore_case),
            (Scalar::Num(a), Scalar::Num(b)) => a == b,
            _ => x == v,
        }),
        Cond::StartsWith { text, ignore_case } => match v {
            Scalar::Text(t) => {
                let head = t
                    .char_indices()
                    .nth(text.chars().count())
                    .map_or(t.as_str(), |(at, _)| t.get(..at).unwrap_or(t));
                same_text(head, text, *ignore_case)
            }
            _ => false,
        },
        Cond::Contains { text, ignore_case } => match v {
            // (the measure's `UPPER`, letter for letter)
            Scalar::Text(t) if *ignore_case => cased(true, t).contains(&cased(true, text)),
            Scalar::Text(t) => t.contains(text.as_str()),
            _ => false,
        },
        Cond::Range { low, high } => {
            let lo_ok = low.as_ref().is_none_or(|(b, inc)| match order(v, b) {
                Some(Greater) => true,
                Some(Equal) => *inc,
                Some(Less) | None => false,
            });
            let hi_ok = high.as_ref().is_none_or(|(b, inc)| match order(v, b) {
                Some(Less) => true,
                Some(Equal) => *inc,
                Some(Greater) | None => false,
            });
            lo_ok && hi_ok
        }
    }
}

/// The style `set` gives `value` (`None`: blank) and which rule gave it (`None`: the fallback),
/// or `None` when nothing styles it.
pub(crate) fn style_for<'a>(
    set: &'a RuleSet,
    value: Option<&Scalar>,
) -> Option<(Option<usize>, &'a Map<String, Value>)> {
    for (i, r) in set.rules.iter().enumerate() {
        if matches(&r.when, value) {
            return Some((Some(i), &r.style));
        }
    }
    set.fallback.as_ref().map(|f| (None, f))
}

/// The attribute a visual takes from a style: `color` for charts; `background` (else `color`)
/// and `font_color` for table and matrix cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Attr {
    Color,
    Background,
    Font,
    /// A table cell's icon (Icons, Field value).
    Icon,
    /// An image beside the value: an Image URL measure bound to the table's or matrix's values.
    Image,
}

/// The attributes a table or matrix cell takes from a generated measure.
pub(crate) const CELL_ATTRS: [Attr; 3] = [Attr::Background, Attr::Font, Attr::Icon];
/// Every attribute that has a generated measure (`Color`: a chart's data colours past the
/// per-value cap, as a "Field value" data colour).
pub(crate) const MEASURE_ATTRS: [Attr; 5] =
    [Attr::Background, Attr::Font, Attr::Icon, Attr::Image, Attr::Color];

impl Attr {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Attr::Color => "color",
            Attr::Background => "background",
            Attr::Font => "font_color",
            Attr::Icon => "icon",
            Attr::Image => "image",
        }
    }

    /// The style's colour for this attribute, unresolved (none for icons and images).
    pub(crate) fn pick(self, style: &Map<String, Value>) -> Option<Color> {
        let v = match self {
            Attr::Color => style.get("color"),
            Attr::Background => style.get("background").or_else(|| style.get("color")),
            Attr::Font => style.get("font_color"),
            Attr::Icon | Attr::Image => None,
        }?;
        parse_color(v, "colour").ok()
    }

    /// Whether `style` gives this attribute.
    fn given(self, style: &Map<String, Value>) -> bool {
        match self {
            Attr::Icon => icon_of(style).is_some(),
            Attr::Image => style.get("image").is_some_and(Value::is_string),
            _ => self.pick(style).is_some(),
        }
    }

    /// The text the generated measure returns for `style`: a colour `#RRGGBB`, or an icon's data
    /// URL; colours resolved by `resolve`.
    pub(crate) fn text(
        self,
        style: &Map<String, Value>,
        resolve: &dyn Fn(&Color) -> Option<String>,
    ) -> Option<String> {
        match self {
            Attr::Icon => {
                let (icon, color) = icon_of(style)?;
                icon_url(icon, &resolve(&color)?)
            }
            Attr::Image => style
                .get("image")
                .and_then(Value::as_str)
                .filter(|u| u.len() <= MAX_IMAGE_URL)
                .map(str::to_string),
            _ => resolve(&self.pick(style)?),
        }
    }
}

/// Whether some style of `set` gives `attr`.
pub(crate) fn uses(set: &RuleSet, attr: Attr) -> bool {
    set.rules
        .iter()
        .map(|r| &r.style)
        .chain(&set.fallback)
        .any(|s| attr.given(s))
}

// ---------------------------------------------------------------------------------------------
// The generated measure (DAX)
// ---------------------------------------------------------------------------------------------

fn dax_scalar(s: &Scalar) -> String {
    match s {
        Scalar::Text(t) => text_literal(t),
        Scalar::Num(n) => {
            let j = crate::visual_props::num_json(*n);
            j.to_string()
        }
        Scalar::Date(d) => {
            let at = crate::preview::filters::parse_date(d);
            at.and_then(crate::preview::filters::date_dax)
                .unwrap_or_else(|| "BLANK()".into())
        }
        Scalar::Bool(b) => if *b { "TRUE()" } else { "FALSE()" }.to_string(),
    }
}

/// The DAX of `c` on the variable `__v` (not blank: blanks are tested first).
fn dax_cond(c: &Cond) -> String {
    match c {
        Cond::Blank => "ISBLANK(__v)".into(),
        Cond::Equals { values, ignore_case } => {
            let text = values.iter().all(|v| matches!(v, Scalar::Text(_)));
            if text && !ignore_case {
                let parts: Vec<String> = values
                    .iter()
                    .map(|v| format!("EXACT(__v, {})", dax_scalar(v)))
                    .collect();
                format!("({})", parts.join(" || "))
            } else {
                let parts: Vec<String> = values.iter().map(dax_scalar).collect();
                format!("__v IN {{{}}}", parts.join(", "))
            }
        }
        Cond::StartsWith { text, ignore_case } => {
            let n = text.chars().count();
            if *ignore_case {
                format!("LEFT(__v, {n}) = {}", text_literal(text))
            } else {
                format!("EXACT(LEFT(__v, {n}), {})", text_literal(text))
            }
        }
        Cond::Contains { text, ignore_case } => {
            if *ignore_case {
                format!("CONTAINSSTRINGEXACT(UPPER(__v), UPPER({}))", text_literal(text))
            } else {
                format!("CONTAINSSTRINGEXACT(__v, {})", text_literal(text))
            }
        }
        Cond::Range { low, high } => {
            let mut parts = Vec::new();
            if let Some((v, inc)) = low {
                parts.push(format!("__v {} {}", if *inc { ">=" } else { ">" }, dax_scalar(v)));
            }
            if let Some((v, inc)) = high {
                parts.push(format!("__v {} {}", if *inc { "<=" } else { "<" }, dax_scalar(v)));
            }
            format!("({})", parts.join(" && "))
        }
    }
}

/// The measure that gives `attr`'s colour (or icon URL) of the one value of `'table'[column]` in
/// the filter context (blank for several values, or none styled), colours resolved by `resolve`.
pub(crate) fn measure_dax(
    table: &str,
    column: &str,
    set: &RuleSet,
    attr: Attr,
    resolve: &dyn Fn(&Color) -> Option<String>,
) -> String {
    let col = format!("'{}'[{}]", table.replace('\'', "''"), column.replace(']', "]]"));
    let color = |s: &Map<String, Value>| {
        attr.text(s, resolve)
            .map_or_else(|| "BLANK()".to_string(), |h| text_literal(&h))
    };
    let mut arms = Vec::new();
    for r in &set.rules {
        let cond = match &r.when {
            Cond::Blank => dax_cond(&r.when),
            other => format!("NOT ISBLANK(__v) && {}", dax_cond(other)),
        };
        arms.push(format!("        {cond}, {}", color(&r.style)));
    }
    let fallback = set.fallback.as_ref().map_or_else(|| "BLANK()".to_string(), color);
    if arms.is_empty() {
        return format!("IF(HASONEVALUE({col}), {fallback})");
    }
    format!(
        "VAR __v = SELECTEDVALUE({col})\nRETURN\n    IF(\n        HASONEVALUE({col}),\n        SWITCH(\n            TRUE(),\n    {},\n            {fallback}\n        )\n    )",
        arms.join(",\n    ")
    )
}
