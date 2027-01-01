//! Value styles applied to the report (docs/formats/value-styles.md, docs/gaps.md G152): the
//! commands `column.set_value_styles`, `column.value_styles` and `model.apply_value_styles`, and
//! the automatic application when a visual gets a styled column.
//!
//! Role: edit visual colour value
//!
//! Each visual gets the styles in a form Power BI Desktop draws:
//! - a chart with the column in its legend (`Series`), or a one-series bar/column chart, pie,
//!   donut, funnel or treemap with it as the category: one `dataPoint.fill` entry per value, with
//!   the `scopeId` selector Desktop writes when a colour is picked for one series or category
//!   (`visual_series.rs`), at most [`MAX_VALUES`] values;
//! - a table with the column in its values: a "Field value" conditional format of the column's
//!   cells (`values.backColor` / `values.fontColor`, `visual_conditional.rs`) from a hidden measure
//!   BIcraft generates on the column's table and rewrites when the rules change; a matrix with the
//!   column on its rows or columns: the same on each of its values;
//! - a table with the column in its values, for a style's `icon`: Icons with Format style Field
//!   value on the column's cells, from a generated hidden Image URL measure giving each value its
//!   Lucide SVG as a `data:` URL (the form Desktop 2.160 drew; a matrix drew none and is skipped);
//! - a table with the column in its values, or a matrix with it on its rows or columns, for a
//!   style's `image`: a generated hidden Image URL measure bound to its values (after the column
//!   in a table, last in a matrix), unbound when no rule gives an image;
//! - any other visual or role: skipped, with the reason.
//!
//! A colour or conditional format already there is kept unless BIcraft wrote it (the colour an
//! earlier rule set gave that value, kept in the annotation's `applied`; a conditional format
//! from a generated measure), or `override: true`. The commands run as one undo step.

use std::collections::HashMap;

use bicraft_model::{Annotation, Measure, SemanticModel};
use bicraft_report::{FieldRef, Report, Visual};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, str_param};
use crate::refs::{field_text, same_field};
use crate::value_styles::{self as vs, ANNOTATION, Attr, Color, GENERATED, Kind, RuleSet, Scalar, Styles};
use crate::visual_props::{Lit, color_text, to_lit, value_kind};
use crate::visual_series::{Ctx, SeriesTarget, decode_selector};

/// Most values written as per-value colours on one visual.
pub(crate) const MAX_VALUES: usize = 500;
/// Most rows read for a column's distinct values.
const MAX_ROWS: usize = 50_000_000;
/// Most values `column.value_styles` previews.
const MAX_PREVIEW: usize = 2_000;
/// Most entries of each report list.
const MAX_REPORTED: usize = 2_000;

/// Charts whose legend (`Series`) values each get their own colour.
const LEGEND_CHARTS: &[&str] = &[
    "barChart",
    "clusteredBarChart",
    "clusteredColumnChart",
    "columnChart",
    "hundredPercentStackedBarChart",
    "hundredPercentStackedColumnChart",
    "lineChart",
    "areaChart",
    "stackedAreaChart",
    "hundredPercentStackedAreaChart",
    "lineClusteredColumnComboChart",
    "lineStackedColumnComboChart",
    "ribbonChart",
    "scatterChart",
];

/// Bar and column charts: their categories take their own colour when the chart shows one
/// series (one value field, no legend).
const BAR_CHARTS: &[&str] = &[
    "barChart",
    "clusteredBarChart",
    "clusteredColumnChart",
    "columnChart",
    "hundredPercentStackedBarChart",
    "hundredPercentStackedColumnChart",
];

/// Charts that colour each category: (type, the category role).
const CATEGORY_CHARTS: &[(&str, &str)] = &[
    ("pieChart", "Category"),
    ("donutChart", "Category"),
    ("funnel", "Category"),
    ("treemap", "Group"),
];

/// How a visual takes a column's styles.
#[derive(Debug, Clone)]
enum Way {
    /// Per-value `dataPoint.fill` entries; past [`MAX_VALUES`] values, a "Field value" data
    /// colour from a generated measure when the chart takes one (`Ok`), else why not.
    Selectors(Result<(), String>),
    /// Conditional formats of these bound fields' cells.
    Cells(Vec<FieldRef>),
}

/// A styled column of the model.
#[derive(Debug, Clone)]
struct Styled {
    table: String,
    column: String,
    kind: Kind,
    styles: Styles,
}

impl Styled {
    fn field(&self) -> FieldRef {
        FieldRef::Column {
            table: self.table.clone(),
            column: self.column.clone(),
        }
    }

    fn text(&self) -> String {
        field_text(&self.field())
    }
}

fn styled_columns(m: &SemanticModel) -> Vec<Styled> {
    let mut out = Vec::new();
    for t in &m.tables {
        for c in &t.columns {
            if let (Some(kind), Some(styles)) = (Kind::of(c), vs::read(c)) {
                out.push(Styled {
                    table: t.name.clone(),
                    column: c.name.clone(),
                    kind,
                    styles,
                });
            }
        }
    }
    out
}

fn count_role(v: &Visual, role: &str) -> usize {
    v.fields
        .iter()
        .filter(|b| b.role.eq_ignore_ascii_case(role))
        .count()
}

/// How visual `v` takes the styles of a column bound in `role`, or why it does not.
fn way(v: &Visual, role: &str) -> Result<Way, String> {
    let vt = v.visual_type.as_deref().unwrap_or_default();
    let is = |r: &str| role.eq_ignore_ascii_case(r);
    if vt == "tableEx" {
        if is("Values") {
            return Ok(Way::Cells(Vec::new()));
        }
        return Err(format!(
            "the column is in the table's {role} role, which has no cells"
        ));
    }
    if vt == "pivotTable" {
        if is("Values") {
            return Ok(Way::Cells(Vec::new()));
        }
        if is("Rows") || is("Columns") {
            let values: Vec<FieldRef> = v
                .fields
                .iter()
                .filter(|b| b.role.eq_ignore_ascii_case("Values"))
                .map(|b| b.field.clone())
                .collect();
            if values.is_empty() {
                return Err("the matrix has no values whose cells could be coloured".into());
            }
            return Ok(Way::Cells(values));
        }
        return Err(format!("the column is in the matrix's {role} role"));
    }
    if is("Series") && LEGEND_CHARTS.contains(&vt) {
        return Ok(Way::Selectors(Err(
            "a chart's legend values take no field-value data colour".into(),
        )));
    }
    if is("Category") && BAR_CHARTS.contains(&vt) {
        if count_role(v, "Series") > 0 {
            return Err(
                "the chart has a legend: its legend values take the colours, not its categories".into(),
            );
        }
        if count_role(v, "Y") != 1 {
            return Err(
                "the chart shows several value fields: Power BI colours its series, not its categories"
                    .into(),
            );
        }
        return Ok(Way::Selectors(field_value_colours(vt)));
    }
    if CATEGORY_CHARTS.iter().any(|(t, r)| *t == vt && is(r)) {
        return Ok(Way::Selectors(field_value_colours(vt)));
    }
    if vt.is_empty() {
        return Err("a visual group has no colours".into());
    }
    Err(format!(
        "a {vt} takes no per-value colour from a column in its {role} role"
    ))
}

/// Whether a chart of type `vt` takes a "Field value" data colour: Microsoft's report theme
/// schema gives its data colours conditional formatting (`dataPoint.fillRule`), as it does for
/// bar and column charts, funnels and treemaps, and not for pies and donuts.
fn field_value_colours(vt: &str) -> Result<(), String> {
    if bicraft_visuals::property(vt, "dataPoint", "fillRule").is_some() {
        Ok(())
    } else {
        Err(format!(
            "a {vt}'s data colours take no field-value format (no conditional data colours in the report theme schema)"
        ))
    }
}

/// Whether the cells of `f` in `v` take the column's icons: Desktop 2.160 drew a "Field value"
/// icon from an SVG data URL in a table's cells of the column itself, and none in a matrix
/// (docs/formats/value-styles.md, "What Desktop draws").
fn icon_cells(v: &Visual, f: &FieldRef, c: &Styled) -> Result<(), String> {
    if v.visual_type.as_deref() != Some("tableEx") {
        return Err(
            "icons go in table cells only: Power BI Desktop 2.160 drew no field-value icon in a matrix"
                .into(),
        );
    }
    if !same_field(f, &c.field()) {
        return Err("icons go in the column's own cells".into());
    }
    Ok(())
}

/// Where a table or matrix takes the column's image measure: a table with the column in its
/// values, right after the column; a matrix with the column on its rows or columns, after its
/// values. Desktop 2.160 drew an Image URL measure in both (docs/formats/value-styles.md).
fn image_place(v: &Visual, c: &Styled) -> Result<usize, String> {
    let col = c.field();
    let at = |role: &str| {
        v.fields
            .iter()
            .position(|b| b.role.eq_ignore_ascii_case(role) && same_field(&b.field, &col))
    };
    match v.visual_type.as_deref() {
        Some("tableEx") => at("Values")
            .map(|i| i + 1)
            .ok_or_else(|| "the column is not among the table's values".to_string()),
        Some("pivotTable") if at("Rows").is_some() || at("Columns").is_some() => Ok(v.fields.len()),
        _ => Err(
            "images go in a table beside the column, or in a matrix with the column on its rows or columns"
                .into(),
        ),
    }
}

/// Binds the column's generated image measure to `v` when its rules give images, and unbinds it
/// when they no longer do.
fn place_image(
    v: &mut Visual,
    m: &SemanticModel,
    c: &Styled,
    out: &mut Out,
    page_name: &str,
    col_text: &str,
) {
    let made = find_generated(m, &c.table, &c.column, Attr::Image).and_then(|(ti, mi)| {
        let t = m.tables.get(ti)?;
        Some((t.name.clone(), t.measures.get(mi)?.name.clone()))
    });
    let wanted = vs::uses(&c.styles.set, Attr::Image);
    let bound = made.as_ref().and_then(|(_, g)| {
        v.fields.iter().position(
            |b| matches!(&b.field, FieldRef::Measure { measure, .. } if measure.eq_ignore_ascii_case(g)),
        )
    });
    let mut b = base(page_name, v, col_text);
    b.insert("attribute".into(), json!("image"));
    match (wanted, made, bound) {
        (true, Some((_, g)), Some(_)) => Out::push(
            &mut out.applied,
            with(
                b,
                json!({"how": "Image URL measure in the visual's values", "measure": g, "changed": false}),
            ),
        ),
        (true, Some((table, g)), None) => match image_place(v, c) {
            Ok(at) => {
                let at = at.min(v.fields.len());
                v.fields.insert(
                    at,
                    bicraft_report::FieldBinding {
                        role: "Values".into(),
                        field: FieldRef::Measure {
                            table,
                            measure: g.clone(),
                        },
                        display_name: None,
                        show_as: None,
                    },
                );
                out.changed = true;
                Out::push(
                    &mut out.applied,
                    with(
                        b,
                        json!({"how": "Image URL measure in the visual's values", "measure": g, "changed": true}),
                    ),
                );
            }
            Err(reason) => Out::push(&mut out.skipped, with(b, json!({"reason": reason}))),
        },
        (true, None, _) => Out::push(
            &mut out.skipped,
            with(b, json!({"reason": "internal: the generated measure is missing"})),
        ),
        (false, _, Some(i)) => {
            v.fields.remove(i);
            out.changed = true;
            Out::push(
                &mut out.applied,
                with(
                    b,
                    json!({"how": "removed (no rule gives an image now)", "changed": true}),
                ),
            );
        }
        (false, _, None) => {}
    }
}

/// A style colour as `#RRGGBB` under the report's theme.
fn resolve(c: &Color, r: Option<&Report>) -> Option<String> {
    match c {
        Color::Hex(h) => Some(h.clone()),
        Color::Theme(n) => {
            let id = i64::try_from(*n).ok()?.checked_add(1)?;
            crate::theme::swatch(r?, id).map(|h| h.to_ascii_uppercase())
        }
    }
}

/// Whether two style colours are written the same way: the same `#RRGGBB` (ignoring case), or
/// the same theme colour.
fn same_color(a: &Color, b: &Color) -> bool {
    match (a, b) {
        (Color::Hex(x), Color::Hex(y)) => x.eq_ignore_ascii_case(y),
        (Color::Theme(x), Color::Theme(y)) => x == y,
        _ => false,
    }
}

/// Whether `a` and `b` show the same colour under report `r`'s theme: a theme colour BIcraft
/// wrote as its `#RRGGBB` value, before it wrote the reference, is still its own.
fn same_shown(a: &Color, b: &Color, r: Option<&Report>) -> bool {
    same_color(a, b)
        || matches!((resolve(a, r), resolve(b, r)), (Some(x), Some(y)) if x.eq_ignore_ascii_case(&y))
}

/// A style colour as a `dataPoint.fill` value: a `'#RRGGBB'` literal, or a theme data colour
/// (`ThemeDataColor` with no shade, as Desktop saves a colour picked from the theme's swatches),
/// which the chart follows when the theme changes.
fn fill_value(c: &Color) -> Value {
    match c {
        Color::Hex(h) => crate::visual_series::color_value(h),
        Color::Theme(n) => json!({"solid": {"color": {"expr": {"ThemeDataColor":
            {"ColorId": n.saturating_add(1), "Percent": 0}}}}}),
    }
}

/// The style colour of a `dataPoint.fill` value written in one of [`fill_value`]'s forms.
fn fill_color(v: &Value) -> Option<Color> {
    if let Some(t) = color_text(v) {
        return Some(Color::Hex(t.to_ascii_uppercase()));
    }
    let tdc = v.get("solid")?.get("color")?.get("expr")?.get("ThemeDataColor")?;
    if tdc
        .get("Percent")
        .and_then(Value::as_f64)
        .is_some_and(|p| p.abs() > 0.0)
    {
        return None;
    }
    let id = tdc.get("ColorId")?.as_u64()?;
    Some(Color::Theme(id.checked_sub(1)?))
}

/// A `series` item of `visual.series` setting (or, with `None`, removing) the data colour of the
/// value `target`.
fn fill_item(target: Value, c: Option<&Color>) -> Value {
    match c {
        None => json!({"target": target, "color": null}),
        Some(Color::Hex(h)) => json!({"target": target, "color": h}),
        Some(t) => json!({"target": target,
            "objects": [{"object": "dataPoint", "property": "fill", "value": fill_value(t)}]}),
    }
}

// ---------------------------------------------------------------------------------------------
// Generated measures
// ---------------------------------------------------------------------------------------------

/// The `GENERATED` annotation of a measure, read.
fn generated_doc(x: &Measure) -> Option<Value> {
    let a = x.annotations.iter().find(|a| a.name == GENERATED)?;
    serde_json::from_str(&a.value).ok()
}

/// The lineage tag of `table[column]`, which a rename keeps.
fn column_tag<'a>(m: &'a SemanticModel, table: &str, column: &str) -> Option<&'a str> {
    m.table(table)?
        .columns
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(column))?
        .lineage_tag
        .as_deref()
}

/// The `GENERATED` annotation the measure of `table[column]`'s `attr` carries.
fn generated_annotation(m: &SemanticModel, table: &str, column: &str, attr: Attr) -> String {
    let mut doc = json!({"table": table, "column": column, "attribute": attr.name()});
    if let (Some(tag), Some(o)) = (column_tag(m, table, column), doc.as_object_mut()) {
        o.insert("lineage_tag".into(), json!(tag));
    }
    doc.to_string()
}

/// The generated measure of `table[column]`'s `attr`: (table index, measure index). It is
/// found by the column's lineage tag, so a renamed column keeps its measures, else by the names
/// its annotation holds (measures written before the tag, a column without one).
fn find_generated(m: &SemanticModel, table: &str, column: &str, attr: Attr) -> Option<(usize, usize)> {
    let tag = column_tag(m, table, column);
    let find = |by_tag: bool| {
        m.tables.iter().enumerate().find_map(|(ti, t)| {
            t.measures.iter().enumerate().find_map(|(mi, x)| {
                let doc = generated_doc(x)?;
                let s = |k: &str| doc.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
                if s("attribute") != attr.name() {
                    return None;
                }
                let hit = if by_tag {
                    doc.get("lineage_tag")
                        .and_then(Value::as_str)
                        .is_some_and(|x| Some(x) == tag)
                } else {
                    s("table").eq_ignore_ascii_case(table) && s("column").eq_ignore_ascii_case(column)
                };
                hit.then_some((ti, mi))
            })
        })
    };
    tag.and_then(|_| find(true)).or_else(|| find(false))
}

/// Whether `name` is a generated measure of `table[column]`.
fn is_generated_of(m: &SemanticModel, name: &str, table: &str, column: &str) -> bool {
    vs::MEASURE_ATTRS.into_iter().any(|a| {
        find_generated(m, table, column, a)
            .and_then(|(ti, mi)| m.tables.get(ti)?.measures.get(mi))
            .is_some_and(|x| x.name.eq_ignore_ascii_case(name))
    })
}

/// The name BIcraft gives the generated measure of `column`'s `attr` (before a number is added
/// when it is taken).
fn base_name(column: &str, attr: Attr) -> String {
    let clean: String = column.chars().filter(|c| !matches!(c, '[' | ']')).collect();
    let what = match attr {
        Attr::Background => "value background",
        Attr::Color => "value colour",
        Attr::Font => "value font colour",
        Attr::Icon => "value icon",
        Attr::Image => "value image",
    };
    format!("{} {what}", clean.trim())
}

/// Whether `name` is a name [`measure_name`] gives `column`'s `attr` measure.
fn is_base_name(name: &str, column: &str, attr: Attr) -> bool {
    let base = base_name(column, attr);
    name.eq_ignore_ascii_case(&base)
        || name
            .get(..base.len())
            .filter(|h| h.eq_ignore_ascii_case(&base))
            .and_then(|_| name.get(base.len()..))
            .and_then(|rest| rest.strip_prefix(' '))
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

fn measure_name(m: &SemanticModel, column: &str, attr: Attr) -> String {
    let base = base_name(column, attr);
    let taken = |n: &str| {
        m.measure(n).is_some()
            || m.tables
                .iter()
                .any(|t| t.columns.iter().any(|c| c.name.eq_ignore_ascii_case(n)))
    };
    if !taken(&base) {
        return base;
    }
    (2..1000)
        .map(|i| format!("{base} {i}"))
        .find(|n| !taken(n))
        .unwrap_or(base)
}

/// What the model edit did to one generated measure.
#[derive(Debug, Clone)]
struct MeasureNote {
    table: String,
    measure: String,
    attribute: &'static str,
    action: &'static str,
}

/// What [`update_model`] does besides rewriting the generated measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Only rewrite the measures that exist (and create those `need` asks for).
    Follow,
    /// Also record the rule set as applied.
    Record,
    /// Remove the generated measures (the styles are removed).
    Remove,
}

/// Brings the generated measures of `st` up to date: those `need` asks for are created, those
/// that exist are rewritten; with [`Mode::Remove`] they are removed, with [`Mode::Record`] `st`'s
/// rule set is recorded as applied.
fn update_model(
    m: &mut SemanticModel,
    st: &Styled,
    need: &[Attr],
    mode: Mode,
    report: Option<&Report>,
    notes: &mut Vec<MeasureNote>,
    checks: &mut Vec<(String, String, String)>,
) {
    for attr in vs::MEASURE_ATTRS {
        let found = find_generated(m, &st.table, &st.column, attr);
        if mode == Mode::Remove {
            if let Some((ti, mi)) = found
                && let Some(t) = m.tables.get_mut(ti)
                && mi < t.measures.len()
            {
                let x = t.measures.remove(mi);
                notes.push(MeasureNote {
                    table: t.name.clone(),
                    measure: x.name,
                    attribute: attr.name(),
                    action: "removed",
                });
            }
            continue;
        }
        let dax = vs::measure_dax(&st.table, &st.column, &st.styles.set, attr, &|c| {
            resolve(c, report)
        });
        let annotation = generated_annotation(m, &st.table, &st.column, attr);
        match found {
            Some((ti, mi)) => {
                // found by the lineage tag after a rename BIcraft did not see: the annotation
                // names the column again
                if let Some(a) = m
                    .tables
                    .get_mut(ti)
                    .and_then(|t| t.measures.get_mut(mi))
                    .and_then(|x| x.annotations.iter_mut().find(|a| a.name == GENERATED))
                    && a.value != annotation
                {
                    a.value.clone_from(&annotation);
                }
                if let Some(t) = m.tables.get_mut(ti)
                    && let Some(x) = t.measures.get_mut(mi)
                    && x.expression != dax
                {
                    x.expression.clone_from(&dax);
                    checks.push((x.name.clone(), dax, t.name.clone()));
                    notes.push(MeasureNote {
                        table: t.name.clone(),
                        measure: x.name.clone(),
                        attribute: attr.name(),
                        action: "updated",
                    });
                }
            }
            None if need.contains(&attr) => {
                let name = measure_name(m, &st.column, attr);
                let Some(t) = m
                    .tables
                    .iter_mut()
                    .find(|t| t.name.eq_ignore_ascii_case(&st.table))
                else {
                    continue;
                };
                t.measures.push(Measure {
                    name: name.clone(),
                    expression: dax.clone(),
                    description: Some(format!(
                        "Generated by BIcraft from the value styles of {}; rewritten when they change.",
                        st.text()
                    )),
                    lineage_tag: Some(crate::edit::new_guid()),
                    is_hidden: true,
                    annotations: vec![Annotation {
                        name: GENERATED.into(),
                        value: annotation,
                    }],
                    // an icon is an image URL: Desktop draws the measure's text as an image
                    extra: if matches!(attr, Attr::Icon | Attr::Image) {
                        let mut e = bicraft_model::Properties::new();
                        e.insert("dataCategory".into(), json!("ImageUrl"));
                        e
                    } else {
                        bicraft_model::Properties::new()
                    },
                    ..Default::default()
                });
                checks.push((name.clone(), dax, t.name.clone()));
                notes.push(MeasureNote {
                    table: t.name.clone(),
                    measure: name,
                    attribute: attr.name(),
                    action: "created",
                });
            }
            None => {}
        }
    }
    if mode == Mode::Record
        && let Some(c) = m.table_mut(&st.table).and_then(|t| {
            t.columns
                .iter_mut()
                .find(|c| c.name.eq_ignore_ascii_case(&st.column))
        })
    {
        let mut styles = st.styles.clone();
        vs::record_applied(&mut styles);
        let text = vs::to_text(&styles);
        match c.annotations.iter_mut().find(|a| a.name == ANNOTATION) {
            Some(a) => a.value = text,
            None => c.annotations.push(Annotation {
                name: ANNOTATION.into(),
                value: text,
            }),
        }
    }
}

/// Runs `update` on a copy of the model and commits it as an edit (its new measures' DAX
/// checked) when it changed anything; returns what it did to the generated measures.
fn edit_model(
    s: &mut Session,
    update: impl FnOnce(&mut SemanticModel, &mut Vec<MeasureNote>, &mut Vec<(String, String, String)>),
) -> Result<Vec<MeasureNote>, String> {
    let current = crate::commands::model(s)?;
    let mut next = current.clone();
    let mut notes = Vec::new();
    let mut checks = Vec::new();
    update(&mut next, &mut notes, &mut checks);
    if next == *current {
        return Ok(notes);
    }
    crate::edit::apply(s, &json!({}), |m| {
        *m = next;
        let mut e = crate::edit::Edit::new(json!({}));
        for (name, dax, table) in &checks {
            e.check(format!("measure [{name}]"), dax, Some(table));
        }
        Ok(e)
    })?;
    Ok(notes)
}

// ---------------------------------------------------------------------------------------------
// Application
// ---------------------------------------------------------------------------------------------

/// Which visuals and columns an application covers.
#[derive(Debug, Clone, Default)]
pub(crate) struct Scope {
    /// Page names or display names (`None`: every page).
    pub pages: Option<Vec<String>>,
    /// Visual names (`None`: every visual).
    pub visuals: Option<Vec<String>>,
    /// Columns (`None`: every styled column).
    pub columns: Option<Vec<(String, String)>>,
    /// Only the columns whose styles apply automatically.
    pub auto_only: bool,
    /// Replace the author's colours.
    pub replace: bool,
}

/// One visual's task: the visual, the styled column (index into the list), how.
struct Task {
    pi: usize,
    vi: usize,
    col: usize,
    way: Result<Way, String>,
}

#[derive(Default)]
struct Out {
    applied: Vec<Value>,
    skipped: Vec<Value>,
    changed: bool,
}

impl Out {
    fn push(list: &mut Vec<Value>, v: Value) {
        if list.len() < MAX_REPORTED {
            list.push(v);
        }
    }
}

fn base(page: &str, v: &Visual, column: &str) -> Map<String, Value> {
    let mut o = Map::new();
    o.insert("page".into(), json!(page));
    o.insert("visual".into(), json!(v.name));
    o.insert("visual_type".into(), json!(v.visual_type));
    o.insert("column".into(), json!(column));
    o
}

fn with(mut o: Map<String, Value>, more: Value) -> Value {
    if let Value::Object(m) = more {
        o.extend(m);
    }
    Value::Object(o)
}

/// A per-value fill colour a visual holds.
struct Fill {
    lit: Lit,
    /// `None`: a fill that is no plain or theme colour (a rule, a measure), the author's.
    color: Option<Color>,
    /// The value as a `series` target.
    target: Value,
}

/// The per-value fill colours visual `v` holds for `field`.
fn value_fills(v: &Visual, field: &FieldRef, model: Option<&SemanticModel>) -> Vec<Fill> {
    let ctx = Ctx::new(v, model);
    let mut out = Vec::new();
    let list = v
        .visual_extra
        .get("objects")
        .and_then(|o| o.get("dataPoint"))
        .and_then(Value::as_array);
    for e in list.into_iter().flatten() {
        let (Some(sel), Some(fill)) = (e.get("selector"), e.get("properties").and_then(|p| p.get("fill")))
        else {
            continue;
        };
        if let Some(t @ SeriesTarget::Value { .. }) = decode_selector(sel, &ctx)
            && let SeriesTarget::Value { field: f, lit } = &t
            && same_field(f, field)
        {
            out.push(Fill {
                lit: lit.clone(),
                color: fill_color(fill),
                target: t.to_json(),
            });
        }
    }
    out
}

/// A chart's conditional data colour (`data_color`) for all its data points, when it has one.
fn chart_colour_cf(v: &Visual) -> Option<Value> {
    let props = crate::visual_props::extract_props(v);
    props
        .get("conditional")?
        .as_array()?
        .iter()
        .find(|c| {
            c.get("target").and_then(Value::as_str) == Some("data_color") && c.get("occurrence").is_none()
        })
        .cloned()
}

/// The conditional-format items of `v` for `series` and `target` (`background`, `font_color`).
fn cf_item(v: &Visual, series: &str, target: &str) -> Option<Value> {
    let props = crate::visual_props::extract_props(v);
    props
        .get("conditional")?
        .as_array()?
        .iter()
        .find(|c| {
            c.get("target").and_then(Value::as_str) == Some(target)
                && c.get("series")
                    .and_then(Value::as_str)
                    .is_some_and(|x| x.eq_ignore_ascii_case(series))
                && c.get("occurrence").is_none()
        })
        .cloned()
}

/// The measure a "Field value" conditional format (a colour or an icon) reads, when it is one.
fn field_value_measure(item: &Value) -> Option<String> {
    let f = item
        .pointer("/rule/field_value/field")
        .or_else(|| item.pointer("/rule/icon_url/field"))?
        .as_str()?;
    let inner = f.strip_prefix('[')?.strip_suffix(']')?;
    Some(inner.replace("]]", "]"))
}

/// The JSON of a scalar as a value of the column, for a selector.
fn lit_of(v: &Value, kind: crate::visual_props::ValueKind) -> Option<Lit> {
    to_lit(v, kind, "value").ok()
}

/// Applies the styles of the columns in `scope` to the report; nothing when the session has no
/// report. One step of the caller's command.
pub(crate) fn apply(s: &mut Session, scope: &Scope) -> Result<Value, String> {
    let model = crate::commands::model(s)?;
    let columns: Vec<Styled> = styled_columns(model)
        .into_iter()
        .filter(|c| !scope.auto_only || c.styles.auto)
        .filter(|c| {
            scope.columns.as_ref().is_none_or(|l| {
                l.iter()
                    .any(|(t, n)| t.eq_ignore_ascii_case(&c.table) && n.eq_ignore_ascii_case(&c.column))
            })
        })
        .collect();
    let Some(report) = s.report.as_ref() else {
        return Ok(
            json!({"applied": [], "skipped": [], "measures": [], "changed": false,
                         "note": "no report is open: nothing to apply"}),
        );
    };
    // the visuals and the columns they show
    let mut tasks = Vec::new();
    for (pi, page) in report.pages.iter().enumerate() {
        if let Some(pages) = &scope.pages
            && !pages
                .iter()
                .any(|p| p == &page.name || p.eq_ignore_ascii_case(&page.display_name))
        {
            continue;
        }
        for (vi, v) in page.visuals.iter().enumerate() {
            if let Some(vis) = &scope.visuals
                && !vis.iter().any(|n| n.eq_ignore_ascii_case(&v.name))
            {
                continue;
            }
            let mut seen: Vec<usize> = Vec::new();
            for b in &v.fields {
                let Some(col) = columns.iter().position(|c| same_field(&b.field, &c.field())) else {
                    continue;
                };
                if seen.contains(&col) {
                    continue;
                }
                seen.push(col);
                let way = way(v, &b.role).map(|w| match w {
                    Way::Cells(list) if list.is_empty() => Way::Cells(vec![b.field.clone()]),
                    other => other,
                });
                tasks.push(Task { pi, vi, col, way });
            }
        }
    }
    // the values of the columns written per value
    let mut values: HashMap<usize, Result<Vec<Value>, String>> = HashMap::new();
    for t in &tasks {
        if matches!(t.way, Ok(Way::Selectors(_))) && !values.contains_key(&t.col) {
            let c = columns.get(t.col).ok_or("internal: column index out of range")?;
            let got = match crate::preview::distinct_values(s, &c.table, &c.column, MAX_ROWS) {
                Ok(Some(v)) => Ok(v),
                Ok(None) => Err("the column's values are not loaded (no data to read them from)".into()),
                Err(e) => Err(format!("the column's values could not be read: {e}")),
            };
            values.insert(t.col, got);
        }
    }
    // the generated measures the tables and matrices need, and the charts past the per-value
    // cap that take a Field value data colour; and the rule sets now applied
    let mut need: HashMap<usize, Vec<Attr>> = HashMap::new();
    for t in &tasks {
        let c = columns.get(t.col).ok_or("internal: column index out of range")?;
        let wanted: &[Attr] = match &t.way {
            Ok(Way::Cells(_)) => &[Attr::Background, Attr::Font, Attr::Icon, Attr::Image],
            Ok(Way::Selectors(Ok(())))
                if values
                    .get(&t.col)
                    .is_some_and(|v| v.as_ref().is_ok_and(|v| v.len() > MAX_VALUES)) =>
            {
                &[Attr::Color]
            }
            _ => &[],
        };
        for &a in wanted {
            if vs::uses(&c.styles.set, a) {
                let n = need.entry(t.col).or_default();
                if !n.contains(&a) {
                    n.push(a);
                }
            }
        }
    }
    let touched: Vec<usize> = {
        let mut v: Vec<usize> = tasks.iter().map(|t| t.col).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let report_copy = s.report.clone();
    let cols = columns.clone();
    let measures = edit_model(s, |m, notes, checks| {
        for &i in &touched {
            if let Some(c) = cols.get(i) {
                let n = need.get(&i).cloned().unwrap_or_default();
                update_model(m, c, &n, Mode::Record, report_copy.as_ref(), notes, checks);
            }
        }
    })?;
    // the columns' annotations now record their sets as applied: the ownership test below uses
    // the sets applied before this run
    let mut out = Out::default();
    let (model, r) = crate::report::parts(s)?;
    let resolver = report_copy.as_ref();
    for t in &tasks {
        let Some(c) = columns.get(t.col) else {
            continue;
        };
        let Some(page) = r.pages.get_mut(t.pi) else {
            continue;
        };
        let page_name = page.name.clone();
        let Some(v) = page.visuals.get_mut(t.vi) else {
            continue;
        };
        let col_text = c.text();
        match &t.way {
            Err(reason) => Out::push(
                &mut out.skipped,
                with(
                    base(&page_name, v, &col_text),
                    json!({"attribute": "color", "reason": reason}),
                ),
            ),
            Ok(Way::Selectors(by_measure)) => {
                let vals = match values.get(&t.col) {
                    Some(Ok(v)) => v,
                    Some(Err(e)) => {
                        Out::push(
                            &mut out.skipped,
                            with(
                                base(&page_name, v, &col_text),
                                json!({"attribute": "color", "reason": e}),
                            ),
                        );
                        continue;
                    }
                    None => continue,
                };
                if !vs::uses(&c.styles.set, Attr::Color)
                    && c.styles.applied.iter().all(|a| !vs::uses(a, Attr::Color))
                {
                    Out::push(
                        &mut out.skipped,
                        with(
                            base(&page_name, v, &col_text),
                            json!({"attribute": "color", "reason": "no rule sets a colour (`color`): charts take only that"}),
                        ),
                    );
                    continue;
                }
                let field = c.field();
                let kind = value_kind(model, &field);
                let fills = value_fills(v, &field, model);
                let keys = crate::datasrc::member_keys(model);
                // a value's colour under a rule set; a theme colour the theme lacks gives none
                let colour_of = |set: &RuleSet, sc: Option<&Scalar>| {
                    vs::style_for(set, sc)
                        .and_then(|(_, st)| Attr::Color.pick(st))
                        .filter(|col| resolve(col, resolver).is_some())
                };
                // a colour one of the rule sets applied before gave the value is BIcraft's own
                let owned = |sc: Option<&Scalar>, e: &Color| {
                    c.styles
                        .applied
                        .iter()
                        .any(|a| colour_of(a, sc).is_some_and(|x| same_shown(&x, e, resolver)))
                };
                let chart_cf = chart_colour_cf(v);
                let ours_cf = chart_cf
                    .as_ref()
                    .and_then(field_value_measure)
                    .is_some_and(|n| model.is_some_and(|m| is_generated_of(m, &n, &c.table, &c.column)));
                if vals.len() > MAX_VALUES {
                    let mut b = base(&page_name, v, &col_text);
                    b.insert("attribute".into(), json!("color"));
                    if let Err(why) = by_measure {
                        Out::push(
                            &mut out.skipped,
                            with(
                                b,
                                json!({"reason": format!(
                                    "the column has {} values; per-value colours are written for at most {MAX_VALUES}, and {why}",
                                    vals.len()
                                )}),
                            ),
                        );
                        continue;
                    }
                    // past the cap: a Field value data colour from the generated measure, and
                    // the per-value colours BIcraft wrote before go
                    let made = model
                        .and_then(|m| {
                            let (ti, mi) = find_generated(m, &c.table, &c.column, Attr::Color)?;
                            m.tables.get(ti)?.measures.get(mi)
                        })
                        .map(|x| x.name.clone());
                    let stale: Vec<Value> = fills
                        .iter()
                        .filter(|f| {
                            // the value as the data spells it: a rule that is exact took that spelling
                            let spelled = vals
                                .iter()
                                .find(|v| lit_of(v, kind).is_some_and(|l| l.same(&f.lit)))
                                .or_else(|| {
                                    vals.iter().find(|v| {
                                        lit_of(v, kind).is_some_and(|l| f.lit.same_value(&l, &keys))
                                    })
                                });
                            let own = f.lit.to_json();
                            f.color.as_ref().is_some_and(|e| {
                                [Some(&own), spelled]
                                    .into_iter()
                                    .flatten()
                                    .any(|v| owned(vs::value_scalar(v, c.kind).as_ref(), e))
                            })
                        })
                        .map(|f| fill_item(f.target.clone(), None))
                        .collect();
                    let mut edits = Map::new();
                    if !stale.is_empty() {
                        edits.insert("series".into(), Value::Array(stale));
                    }
                    let wanted = vs::uses(&c.styles.set, Attr::Color);
                    let mut report = None;
                    match (wanted, &made) {
                        (true, Some(g)) => {
                            let same = chart_cf
                                .as_ref()
                                .and_then(field_value_measure)
                                .is_some_and(|n| n.eq_ignore_ascii_case(g));
                            if same || chart_cf.is_none() || ours_cf || scope.replace {
                                if !same {
                                    let field = format!("[{}]", g.replace(']', "]]"));
                                    edits.insert(
                                        "conditional".into(),
                                        json!([{"target": "data_color", "rule": {"field_value": {"field": field}}}]),
                                    );
                                }
                                report = Some(g.clone());
                            } else {
                                Out::push(
                                    &mut out.skipped,
                                    with(
                                        b.clone(),
                                        json!({"reason": "the author's conditional data colour is kept (override: true replaces it)"}),
                                    ),
                                );
                            }
                        }
                        (true, None) => Out::push(
                            &mut out.skipped,
                            with(
                                b.clone(),
                                json!({"reason": "internal: the generated measure is missing"}),
                            ),
                        ),
                        (false, _) if ours_cf => {
                            edits.insert(
                                "conditional".into(),
                                json!([{"target": "data_color", "rule": null}]),
                            );
                        }
                        (false, _) => {}
                    }
                    let changes = if edits.is_empty() {
                        Ok(Vec::new())
                    } else {
                        crate::visual_props::apply_props(v, &Value::Object(edits), model)
                    };
                    match changes {
                        Ok(ch) => {
                            out.changed |= !ch.is_empty();
                            let done = match report {
                                Some(g) => {
                                    json!({"how": "Field value data colour from a generated measure (dataPoint.fill)",
                                                  "values": vals.len(), "measure": g, "changed": !ch.is_empty()})
                                }
                                None if !ch.is_empty() => {
                                    json!({"how": "removed (no rule sets a colour now)", "changed": true})
                                }
                                None => continue,
                            };
                            Out::push(&mut out.applied, with(b, done));
                        }
                        Err(e) => Out::push(&mut out.skipped, with(b, json!({"reason": e}))),
                    }
                    continue;
                }
                let mut items = Vec::new();
                let mut kept = Vec::new();
                for val in vals {
                    let sc = vs::value_scalar(val, c.kind);
                    let target = colour_of(&c.styles.set, sc.as_ref());
                    let Some(lit) = lit_of(val, kind) else {
                        continue;
                    };
                    let existing = fills
                        .iter()
                        .find(|f| f.lit.same(&lit))
                        .or_else(|| fills.iter().find(|f| f.lit.same_value(&lit, &keys)));
                    let write = match (existing, &target) {
                        (None, None) => false,
                        (None, Some(_)) => true,
                        (Some(Fill { color: Some(e), .. }), Some(tg)) if same_color(e, tg) => false,
                        (Some(f), _) => {
                            let mine = f.color.as_ref().is_some_and(|e| owned(sc.as_ref(), e));
                            if mine || scope.replace {
                                true
                            } else {
                                if target.is_some() {
                                    kept.push(
                                        json!({"value": val, "color": f.color.as_ref().map(vs::color_json)}),
                                    );
                                }
                                false
                            }
                        }
                    };
                    if write {
                        items.push(fill_item(
                            json!({"field": col_text, "value": val}),
                            target.as_ref(),
                        ));
                    }
                }
                let n = items.len();
                let mut edits = Map::new();
                if !items.is_empty() {
                    edits.insert("series".into(), Value::Array(items));
                }
                // under the cap again: the Field value data colour BIcraft wrote goes
                if ours_cf {
                    edits.insert(
                        "conditional".into(),
                        json!([{"target": "data_color", "rule": null}]),
                    );
                }
                let changes = if edits.is_empty() {
                    Ok(Vec::new())
                } else {
                    crate::visual_props::apply_props(v, &Value::Object(edits), model)
                };
                match changes {
                    Ok(ch) => {
                        out.changed |= !ch.is_empty();
                        Out::push(
                            &mut out.applied,
                            with(
                                base(&page_name, v, &col_text),
                                json!({"attribute": "color", "how": "per-value data colours (dataPoint.fill)",
                                       "values": vals.len(), "written": n, "changed": !ch.is_empty()}),
                            ),
                        );
                    }
                    Err(e) => Out::push(
                        &mut out.skipped,
                        with(
                            base(&page_name, v, &col_text),
                            json!({"attribute": "color", "reason": e}),
                        ),
                    ),
                }
                if !kept.is_empty() {
                    Out::push(
                        &mut out.skipped,
                        with(
                            base(&page_name, v, &col_text),
                            json!({"attribute": "color", "values": kept,
                                   "reason": "the author's colours are kept (override: true replaces them)"}),
                        ),
                    );
                }
            }
            Ok(Way::Cells(series)) => {
                let Some(m) = model else {
                    continue;
                };
                let mut items = Vec::new();
                for f in series {
                    let st = field_text(f);
                    for attr in vs::CELL_ATTRS {
                        let target = attr.name();
                        let made = find_generated(m, &c.table, &c.column, attr)
                            .and_then(|(ti, mi)| m.tables.get(ti)?.measures.get(mi))
                            .map(|x| x.name.clone());
                        let wanted = vs::uses(&c.styles.set, attr);
                        if attr == Attr::Icon
                            && let Err(reason) = icon_cells(v, f, c)
                        {
                            if wanted {
                                let mut b = base(&page_name, v, &col_text);
                                b.insert("series".into(), json!(st));
                                b.insert("attribute".into(), json!(target));
                                Out::push(&mut out.skipped, with(b, json!({"reason": reason})));
                            }
                            continue;
                        }
                        let existing = cf_item(v, &st, target);
                        let ours = existing
                            .as_ref()
                            .and_then(field_value_measure)
                            .is_some_and(|n| is_generated_of(m, &n, &c.table, &c.column));
                        let mut b = base(&page_name, v, &col_text);
                        b.insert("series".into(), json!(st));
                        b.insert("attribute".into(), json!(target));
                        match (wanted, &existing, made) {
                            (true, _, Some(g)) => {
                                let same = existing
                                    .as_ref()
                                    .and_then(field_value_measure)
                                    .is_some_and(|n| n.eq_ignore_ascii_case(&g));
                                if same {
                                    Out::push(
                                        &mut out.applied,
                                        with(
                                            b,
                                            json!({"how": "Field value conditional format", "measure": g, "changed": false}),
                                        ),
                                    );
                                } else if existing.is_none() || ours || scope.replace {
                                    let field = format!("[{}]", g.replace(']', "]]"));
                                    let rule = if attr == Attr::Icon {
                                        json!({"icon_url": {"field": field}})
                                    } else {
                                        json!({"field_value": {"field": field}})
                                    };
                                    items.push(json!({"target": target, "series": st, "rule": rule}));
                                    Out::push(
                                        &mut out.applied,
                                        with(
                                            b,
                                            json!({"how": "Field value conditional format", "measure": g, "changed": true}),
                                        ),
                                    );
                                } else {
                                    Out::push(
                                        &mut out.skipped,
                                        with(
                                            b,
                                            json!({"reason": "the author's conditional format is kept (override: true replaces it)"}),
                                        ),
                                    );
                                }
                            }
                            (true, _, None) => Out::push(
                                &mut out.skipped,
                                with(b, json!({"reason": "internal: the generated measure is missing"})),
                            ),
                            (false, Some(_), _) if ours => {
                                items.push(json!({"target": target, "series": st, "rule": null}));
                                Out::push(
                                    &mut out.applied,
                                    with(
                                        b,
                                        json!({"how": "removed (no rule sets it now)", "changed": true}),
                                    ),
                                );
                            }
                            (false, ..) => {}
                        }
                    }
                }
                if !items.is_empty() {
                    match crate::visual_props::apply_props(v, &json!({"conditional": items}), model) {
                        Ok(ch) => out.changed |= !ch.is_empty(),
                        Err(e) => Out::push(
                            &mut out.skipped,
                            with(base(&page_name, v, &col_text), json!({"reason": e})),
                        ),
                    }
                }
                place_image(v, m, c, &mut out, &page_name, &col_text);
            }
        }
    }
    if out.changed {
        s.report_dirty = true;
    }
    Ok(json!({
        "applied": out.applied,
        "skipped": out.skipped,
        "measures": measures.iter().map(|n| json!({"table": n.table, "measure": n.measure,
            "attribute": n.attribute, "action": n.action})).collect::<Vec<_>>(),
        "changed": out.changed || !measures.is_empty(),
    }))
}

// ---------------------------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------------------------

fn column_of<'a>(
    m: &'a SemanticModel,
    table: &str,
    column: &str,
) -> Result<(&'a bicraft_model::Table, &'a bicraft_model::Column), String> {
    let t = m.table(table).ok_or_else(|| crate::not_found::table(m, table))?;
    let c = t
        .columns
        .iter()
        .find(|c| !c.is_row_number() && c.name.eq_ignore_ascii_case(column))
        .ok_or_else(|| crate::not_found::column(t, column))?;
    Ok((t, c))
}

fn str_list(p: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s == "all" => Ok(None),
        Some(Value::Array(a)) if a.len() <= 10_000 => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("`{key}` lists names (strings)"))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(_) => Err(format!("`{key}` must be \"all\" or a list of names")),
    }
}

/// `column.set_value_styles {table, column, styles | null, apply?, override?}`.
pub(crate) fn column_set_value_styles(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["table", "column", "styles", "apply", "override"])?;
    let table = str_param(p, "table")?;
    let column = str_param(p, "column")?;
    let replace = opt_bool(p, "override")?.unwrap_or(false);
    let apply_param = opt_bool(p, "apply")?;
    let model = crate::commands::model(s)?;
    let (t, c) = column_of(model, table, column)?;
    let (tn, cn) = (t.name.clone(), c.name.clone());
    let kind = Kind::of(c).ok_or_else(|| {
        format!(
            "column `{cn}` holds {} values; value styles take text, number, date or true/false columns",
            c.data_type.as_tmsl().unwrap_or("unknown")
        )
    })?;
    let previous = vs::read(c);
    let styles = p
        .get("styles")
        .ok_or("missing parameter `styles` ({rules, fallback?, auto?}, or null to remove them)")?;
    let new = if styles.is_null() {
        None
    } else {
        Some(vs::parse_param(styles, kind)?)
    };
    let applied = previous.as_ref().map(|x| x.applied.clone()).unwrap_or_default();
    // the annotation first; a removal keeps the applied sets for the un-application below
    let st = Styles {
        set: new.as_ref().map(|(set, _)| set.clone()).unwrap_or_default(),
        auto: new.as_ref().is_none_or(|(_, a)| *a),
        applied,
    };
    let styled = Styled {
        table: tn.clone(),
        column: cn.clone(),
        kind,
        styles: st.clone(),
    };
    let report_copy = s.report.clone();
    let text = vs::to_text(&st);
    let mut measures = edit_model(s, |m, notes, checks| {
        if let Some(col) = m
            .table_mut(&tn)
            .and_then(|t| t.columns.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&cn)))
        {
            match col.annotations.iter_mut().find(|a| a.name == ANNOTATION) {
                Some(a) => a.value.clone_from(&text),
                None => col.annotations.push(Annotation {
                    name: ANNOTATION.into(),
                    value: text.clone(),
                }),
            }
        }
        // generated measures follow the rules
        update_model(m, &styled, &[], Mode::Follow, report_copy.as_ref(), notes, checks);
    })?;
    let apply_now = new.is_none() || apply_param.unwrap_or(st.auto);
    let mut result = json!({"table": tn, "column": cn, "styles": new.as_ref().map(|(set, auto)| {
        let mut o = vs::set_json(set);
        o.insert("auto".into(), json!(auto));
        Value::Object(o)
    })});
    if apply_now && s.report.is_some() {
        let applied = apply(
            s,
            &Scope {
                columns: Some(vec![(tn.clone(), cn.clone())]),
                replace,
                ..Scope::default()
            },
        )?;
        if let Some(o) = result.as_object_mut() {
            o.insert(
                "applied".into(),
                applied.get("applied").cloned().unwrap_or(json!([])),
            );
            o.insert(
                "skipped".into(),
                applied.get("skipped").cloned().unwrap_or(json!([])),
            );
        }
        if let Some(Value::Array(list)) = applied.get("measures") {
            for x in list {
                measures.push(MeasureNote {
                    table: x.get("table").and_then(Value::as_str).unwrap_or_default().into(),
                    measure: x
                        .get("measure")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                    attribute: match x.get("attribute").and_then(Value::as_str) {
                        Some("font_color") => "font_color",
                        Some("icon") => "icon",
                        Some("image") => "image",
                        Some("color") => "color",
                        _ => "background",
                    },
                    action: match x.get("action").and_then(Value::as_str) {
                        Some("created") => "created",
                        _ => "updated",
                    },
                });
            }
        }
    }
    if new.is_none() {
        // removed: the annotation and the generated measures go
        let gone = Styled {
            table: tn.clone(),
            column: cn.clone(),
            kind,
            styles: st,
        };
        let more = edit_model(s, |m, notes, checks| {
            update_model(m, &gone, &[], Mode::Remove, None, notes, checks);
            if let Some(col) = m
                .table_mut(&tn)
                .and_then(|t| t.columns.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&cn)))
            {
                col.annotations.retain(|a| a.name != ANNOTATION);
            }
        })?;
        measures.extend(more);
    }
    if let Some(o) = result.as_object_mut() {
        o.insert(
            "measures".into(),
            Value::Array(
                measures
                    .iter()
                    .map(|n| json!({"table": n.table, "measure": n.measure, "attribute": n.attribute, "action": n.action}))
                    .collect(),
            ),
        );
        o.insert("applied_to_report".into(), json!(apply_now && s.report.is_some()));
    }
    Ok(result)
}

/// `model.apply_value_styles {pages?, visuals?, columns?, override?}`.
pub(crate) fn model_apply_value_styles(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["pages", "visuals", "columns", "override"])?;
    crate::report::report_ref(s)?;
    let columns = match str_list(p, "columns")? {
        None => None,
        Some(list) => Some(
            list.iter()
                .map(|t| {
                    let f = crate::refs::parse_field(t)?;
                    match f {
                        crate::refs::ParsedField::Qualified { table, name } => Ok((table, name)),
                        _ => Err(format!("`columns`: {t} is not a column (Table[Column])")),
                    }
                })
                .collect::<Result<Vec<_>, String>>()?,
        ),
    };
    let model = crate::commands::model(s)?;
    if let Some(list) = &columns {
        for (t, c) in list {
            let (_, col) = column_of(model, t, c)?;
            if vs::read(col).is_none() {
                return Err(format!(
                    "column {} has no value styles (column.set_value_styles sets them)",
                    crate::edit::dax_column(t, c)
                ));
            }
        }
    }
    apply(
        s,
        &Scope {
            pages: str_list(p, "pages")?,
            visuals: str_list(p, "visuals")?,
            columns,
            auto_only: false,
            replace: opt_bool(p, "override")?.unwrap_or(false),
        },
    )
}

/// `column.value_styles {table, column, limit?}` (read-only): the rules and the style each value
/// gets.
pub(crate) fn column_value_styles(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["table", "column", "limit", "styles"])?;
    let table = str_param(p, "table")?;
    let column = str_param(p, "column")?;
    let limit = match p.get("limit") {
        None | Some(Value::Null) => 200,
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=MAX_PREVIEW).contains(n))
            .ok_or_else(|| format!("`limit` must be a whole number from 1 to {MAX_PREVIEW}"))?,
    };
    let model = crate::commands::model(s)?;
    let (t, c) = column_of(model, table, column)?;
    let kind = Kind::of(c);
    // rules given here are previewed (the dialog's), not saved
    let styles = match (p.get("styles"), kind) {
        (None | Some(Value::Null), _) => vs::read(c),
        (Some(_), None) => return Err(format!("column `{}` cannot take value styles (its type)", c.name)),
        (Some(given), Some(k)) => {
            let (set, auto) = vs::parse_param(given, k)?;
            Some(Styles {
                set,
                auto,
                applied: Vec::new(),
            })
        }
    };
    let r = s.report.as_ref();
    let generated: Vec<Value> = vs::MEASURE_ATTRS
        .into_iter()
        .filter_map(|a| {
            let (ti, mi) = find_generated(model, &t.name, &c.name, a)?;
            let tb = model.tables.get(ti)?;
            Some(json!({"table": tb.name, "measure": tb.measures.get(mi)?.name, "attribute": a.name()}))
        })
        .collect();
    let mut out = json!({
        "table": t.name,
        "column": c.name,
        "data_type": c.data_type.as_tmsl(),
        "kind": kind.map(|k| match k { Kind::Text => "text", Kind::Number => "number", Kind::Date => "date", Kind::Bool => "boolean" }),
        "styles": styles.as_ref().map(|st| {
            let mut o = vs::set_json(&st.set);
            o.insert("auto".into(), json!(st.auto));
            Value::Object(o)
        }),
        "measures": generated,
    });
    let (Some(st), Some(kind)) = (styles, kind) else {
        return Ok(out);
    };
    let (values, available) = match crate::preview::distinct_values(s, &t.name, &c.name, MAX_ROWS)? {
        Some(v) => (v, true),
        None => (Vec::new(), false),
    };
    let count = values.len();
    // a sample of a long list: evenly spread over it
    let step = count.div_ceil(limit).max(1);
    let preview: Vec<Value> = values
        .iter()
        .step_by(step)
        .take(limit)
        .map(|v| {
            let sc: Option<Scalar> = vs::value_scalar(v, kind);
            let mut o = Map::new();
            o.insert("value".into(), v.clone());
            match vs::style_for(&st.set, sc.as_ref()) {
                Some((rule, style)) => {
                    o.insert("rule".into(), rule.map_or(json!("fallback"), |i| json!(i)));
                    for a in [Attr::Color, Attr::Background, Attr::Font] {
                        if let Some(h) = a.pick(style).and_then(|c| resolve(&c, r)) {
                            o.insert(a.name().into(), json!(h));
                        }
                    }
                    if let Some((icon, color)) = vs::icon_of(style) {
                        o.insert(
                            "icon".into(),
                            json!({"name": icon.name, "color": resolve(&color, r)}),
                        );
                    }
                    if let Some(u) = style.get("image").and_then(Value::as_str) {
                        let kind = if u.starts_with("data:image/png") {
                            "png"
                        } else if u.starts_with("data:image/svg") {
                            "svg"
                        } else {
                            "web"
                        };
                        o.insert("image".into(), json!({"kind": kind, "bytes": u.len()}));
                    }
                }
                None => {
                    o.insert("rule".into(), Value::Null);
                }
            }
            Value::Object(o)
        })
        .collect();
    if let Some(o) = out.as_object_mut() {
        o.insert("values".into(), Value::Array(preview));
        o.insert("count".into(), json!(count));
        o.insert("sampled".into(), json!(step > 1));
        o.insert("available".into(), json!(available));
    }
    Ok(out)
}

/// After a command that bound fields to a visual (`visual.add`, `visual.bind`…): the styles of
/// the columns it shows that apply automatically. Part of the command's undo step; `None` when
/// there was nothing to do. Never fails the command.
fn after_bind(s: &mut Session, id: &str, params: &Value, result: &Map<String, Value>) -> Option<Value> {
    const BINDS: &[&str] = &[
        "visual.add",
        "visual.bind",
        "visual.move_field",
        "visual.set_type",
        "visual.bind_hierarchy",
    ];
    if !BINDS.contains(&id) {
        return None;
    }
    let model = s.model.as_ref()?;
    // cheap test first: no styled column, nothing to do
    if !model.tables.iter().any(|t| {
        t.columns
            .iter()
            .any(|c| c.annotations.iter().any(|a| a.name == ANNOTATION))
    }) {
        return None;
    }
    let visual = result
        .get("visual")
        .and_then(Value::as_str)
        .or_else(|| params.get("visual").and_then(Value::as_str))?
        .to_string();
    let page = result
        .get("page")
        .and_then(Value::as_str)
        .or_else(|| params.get("page").and_then(Value::as_str))
        .map(str::to_string);
    let out = apply(
        s,
        &Scope {
            pages: page.map(|p| vec![p]),
            visuals: Some(vec![visual]),
            auto_only: true,
            ..Scope::default()
        },
    )
    .ok()?;
    let any = out
        .get("applied")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
        || out
            .get("skipped")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
    any.then_some(out)
}

/// After a command, in its undo step (never failing it): a visual that got a styled column takes
/// its styles ([`after_bind`]); a renamed column's or table's generated measures follow
/// ([`after_rename`]); a theme change rewrites the generated measures' colours
/// ([`after_theme`]). `None` when there was nothing to do.
pub(crate) fn after_command(
    s: &mut Session,
    id: &str,
    params: &Value,
    result: &Map<String, Value>,
) -> Option<Value> {
    match id {
        "column.rename" | "column.set" | "table.rename" => after_rename(s, id, result),
        _ if id.starts_with("theme.") && crate::is_mutating(id) => after_theme(s),
        _ => after_bind(s, id, params, result),
    }
}

/// What [`edit_model`] did, as the commands report it.
fn notes_json(notes: &[MeasureNote]) -> Vec<Value> {
    notes
        .iter()
        .map(
            |n| json!({"table": n.table, "measure": n.measure, "attribute": n.attribute, "action": n.action}),
        )
        .collect()
}

/// After a theme command: the generated measures give their theme colours under the new theme
/// (a chart's per-value colours refer to the theme's colours and follow by themselves).
fn after_theme(s: &mut Session) -> Option<Value> {
    let columns = styled_columns(s.model.as_ref()?);
    if columns.is_empty() {
        return None;
    }
    let report = s.report.clone();
    let notes = edit_model(s, |m, notes, checks| {
        for c in &columns {
            update_model(m, c, &[], Mode::Follow, report.as_ref(), notes, checks);
        }
    })
    .ok()?;
    (!notes.is_empty()).then(|| json!({"measures": notes_json(&notes)}))
}

/// After `column.rename`, `column.set` with a new name or `table.rename`: the generated measures
/// of the renamed column (or of the renamed table's columns) follow it. Their annotation names
/// the new column; a measure that still has the name BIcraft gave it for the old column takes
/// the one for the new column (`measure.rename`, the report's references following); their DAX
/// is rewritten. A later application finds them, so none is made twice.
fn after_rename(s: &mut Session, id: &str, result: &Map<String, Value>) -> Option<Value> {
    let text = |k: &str| result.get(k).and_then(Value::as_str).map(str::to_string);
    // (old table, old column or None for every column, new table, new column)
    let (old_table, old_column, new_table, new_column) = if id == "table.rename" {
        (text("renamed")?, None, text("to")?, None)
    } else {
        let table = text("table")?;
        (table.clone(), Some(text("renamed")?), table, text("column"))
    };
    let m = s.model.as_ref()?;
    let tag = new_column
        .as_deref()
        .and_then(|c| column_tag(m, &new_table, c))
        .map(str::to_string);
    // (table index, measure index, attribute, the column it now styles)
    let mut moved: Vec<(usize, usize, Attr, String)> = Vec::new();
    for (ti, t) in m.tables.iter().enumerate() {
        for (mi, x) in t.measures.iter().enumerate() {
            let Some(doc) = generated_doc(x) else {
                continue;
            };
            let get = |k: &str| doc.get(k).and_then(Value::as_str).unwrap_or_default();
            let Some(attr) = vs::MEASURE_ATTRS
                .into_iter()
                .find(|a| a.name() == get("attribute"))
            else {
                continue;
            };
            let named = get("table").eq_ignore_ascii_case(&old_table)
                && old_column
                    .as_deref()
                    .is_none_or(|c| get("column").eq_ignore_ascii_case(c));
            let tagged = tag.is_some() && doc.get("lineage_tag").and_then(Value::as_str) == tag.as_deref();
            if named || tagged {
                let column = new_column.clone().unwrap_or_else(|| get("column").to_string());
                moved.push((ti, mi, attr, column));
            }
        }
    }
    if moved.is_empty() {
        return None;
    }
    // the annotations first, then the names (a rename goes through `measure.rename`)
    let mut renames: Vec<(String, String, String)> = Vec::new();
    let notes = edit_model(s, |m, notes, _| {
        for (ti, mi, attr, column) in &moved {
            let annotation = generated_annotation(m, &new_table, column, *attr);
            let wanted = |x: &Measure| {
                old_column
                    .as_deref()
                    .is_some_and(|old| is_base_name(&x.name, old, *attr))
                    .then(|| measure_name(m, column, *attr))
            };
            let Some(x) = m.tables.get(*ti).and_then(|t| t.measures.get(*mi)) else {
                continue;
            };
            let new_name = wanted(x);
            let Some(t) = m.tables.get_mut(*ti) else {
                continue;
            };
            let table_name = t.name.clone();
            let Some(x) = t.measures.get_mut(*mi) else {
                continue;
            };
            if let Some(a) = x.annotations.iter_mut().find(|a| a.name == GENERATED)
                && a.value != annotation
            {
                a.value = annotation;
                notes.push(MeasureNote {
                    table: table_name.clone(),
                    measure: x.name.clone(),
                    attribute: attr.name(),
                    action: "updated",
                });
            }
            if let Some(n) = new_name
                && !n.eq_ignore_ascii_case(&x.name)
            {
                renames.push((table_name, x.name.clone(), n));
            }
        }
    })
    .ok()?;
    let mut out = notes_json(&notes);
    for (table, old, new) in renames {
        let p = json!({"name": old, "new_name": new, "table": table, "update_report": true});
        if crate::edit::measure_rename(s, &p).is_ok() {
            out.push(json!({"table": table, "measure": new, "renamed_from": old, "action": "renamed"}));
        }
    }
    // the DAX follows the column (also when the rename did not rewrite DAX)
    if let Some(columns) = s.model.as_ref().map(styled_columns) {
        let report = s.report.clone();
        let followed = columns
            .into_iter()
            .filter(|c| {
                c.table.eq_ignore_ascii_case(&new_table)
                    && new_column
                        .as_deref()
                        .is_none_or(|n| c.column.eq_ignore_ascii_case(n))
            })
            .collect::<Vec<_>>();
        if let Ok(more) = edit_model(s, |m, notes, checks| {
            for c in &followed {
                update_model(m, c, &[], Mode::Follow, report.as_ref(), notes, checks);
            }
        }) {
            out.extend(notes_json(&more));
        }
    }
    Some(json!({"measures": out}))
}
