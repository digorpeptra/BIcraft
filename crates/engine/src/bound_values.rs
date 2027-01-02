//! Measure-bound visual properties (`docs/dev/viewer.md`, "Values bound to a measure"): the dynamic values
//! of text box runs, a button's text and fill, a visual's title and subtitle, the conditional
//! (fx) destination and tooltip of a button's, image's or shape's action. Desktop evaluates
//! each measure in the visual's filter context (report, page and visual filters, slicers) without
//! the visual's own grouping; the preview does the same through a field-less copy of the visual
//! that binds just those measures ([`synthetic`], evaluated by `preview::report_bound`).
//!
//! [`apply`] puts the values into the snapshot: text runs (`text.paragraphs[].runs[]` with a
//! `bound` selector id), `button.text` / `button.fill`, `title`, `format.subtitle.text`. When a
//! value cannot be evaluated the visual gets `preview_reason`, and the renderer marks it
//! `preview` instead of drawing it as if it were complete.

use bicraft_model::SemanticModel;
use bicraft_report::{FieldBinding, FieldRef, Report, Visual};
use serde_json::{Map, Value, json};

/// Most bound values read for one visual.
const MAX_BOUND: usize = 50;
/// Longest bound text carried.
const MAX_TEXT: usize = 4000;

/// Where a bound value goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Slot {
    /// A text box run whose value is `{propertyIdentifier: {objectName: "values"}, selector: {id}}`.
    Run(String),
    ButtonText,
    ButtonFill,
    Title,
    Subtitle,
    /// A conditional (fx) action destination: `visualLink.navigationSection`,
    /// `drillthroughSection`, `bookmark` or `webUrl` (`action.dynamic_destination`).
    ActionDestination,
    /// A conditional action tooltip: `visualLink.tooltip` (`action.dynamic_tooltip`).
    ActionTooltip,
    /// A constant line whose value is a measure (`y1AxisReferenceLine` / `xAxisReferenceLine`
    /// `value`): the snapshot's `format.reference_lines` items with this `value_measure`.
    RefLine(String),
    /// An axis bound whose value is a measure (`categoryAxis` / `valueAxis` `start`, `end`,
    /// `secStart`, `secEnd`): the snapshot's `format.<axis>.<min | max>` (`x_axis`, `y_axis`,
    /// `y2_axis`).
    AxisBound(&'static str, &'static str),
    /// A new card's reference label (`referenceLabel` entry `k`): its `value`, or its detail
    /// (`referenceLabelDetail.detailValue`, `true`): the snapshot's
    /// `format.card.reference_labels[k]`.
    RefLabel(usize, bool),
    /// A decomposition tree's positive bar colour from a measure (`dataBars.positiveBarColor`):
    /// Power BI Desktop 2.161.732.0 colours every positive bar, the root's too, with the measure's
    /// value at the tree's total (docs/dev/render.md, "Decomposition tree"); the snapshot's
    /// `data.decomp.options.dataBars.positiveBarColor`.
    DecompBarColor,
    /// A colour of a visual of BIcraft's chart pack that a measure sets for the whole visual (a
    /// Waterfall+'s total, a gauge without rows): the layout option of the snapshot's
    /// `chart_pack.options` it feeds.
    PackColor(&'static str),
}

/// Most reference labels read on one new card.
const MAX_REF_LABELS: usize = 10;

/// The new card's reference labels of `objects`: each `referenceLabel` entry's selector, its
/// value's field, and its detail's field (`referenceLabelDetail` with the same selector, else
/// the one without).
fn ref_labels(objects: Option<&Value>) -> Vec<(Option<Value>, FieldRef, Option<FieldRef>)> {
    let mut out = Vec::new();
    for e in objects
        .and_then(|o| o.get("referenceLabel"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_REF_LABELS)
    {
        let Some(f) = expr_field(e.get("properties").and_then(|p| p.get("value"))) else {
            continue;
        };
        let sel = e.get("selector").filter(|s| !s.is_null()).cloned();
        let detail = same_selector(objects, "referenceLabelDetail", sel.as_ref())
            .and_then(|d| expr_field(d.get("detailValue")));
        out.push((sel, f, detail));
    }
    out
}

/// The properties of the `object` entry whose selector is `sel`, else of the one without a
/// selector.
fn same_selector<'a>(
    objects: Option<&'a Value>,
    object: &str,
    sel: Option<&Value>,
) -> Option<&'a Map<String, Value>> {
    let list = objects?.get(object)?.as_array()?;
    let props = |e: &'a Value| e.get("properties").and_then(Value::as_object);
    let unselected = |e: &&Value| e.get("selector").is_none_or(Value::is_null);
    let default_state = |e: &&Value| e.pointer("/selector/id").and_then(Value::as_str) == Some("default");
    sel.and_then(|s| list.iter().find(|e| e.get("selector") == Some(s)))
        .or_else(|| list.iter().find(unselected))
        .or_else(|| list.iter().find(default_state))
        .and_then(props)
}

/// The axis bounds a measure may set: (object, property, `format` axis key, bound key).
const AXIS_BOUNDS: &[(&str, &str, &str, &str)] = &[
    ("categoryAxis", "start", "x_axis", "min"),
    ("categoryAxis", "end", "x_axis", "max"),
    ("valueAxis", "start", "y_axis", "min"),
    ("valueAxis", "end", "y_axis", "max"),
    ("valueAxis", "secStart", "y2_axis", "min"),
    ("valueAxis", "secEnd", "y2_axis", "max"),
];

/// The first entry of `objects.<object>` (`visual_extra.objects`) whose selector is
/// `{"id": state}`, else the one without a selector.
pub(crate) fn object_entry<'a>(
    v: &'a Visual,
    object: &str,
    state: Option<&str>,
) -> Option<&'a Map<String, Value>> {
    entry(v.visual_extra.get("objects"), object, state)
}

/// The entry of `<group>.<object>` for `state` (`selector.id`), else the one without a selector.
fn entry<'a>(group: Option<&'a Value>, object: &str, state: Option<&str>) -> Option<&'a Map<String, Value>> {
    let list = group?.get(object)?.as_array()?;
    let props = |e: &'a Value| e.get("properties").and_then(Value::as_object);
    if let Some(s) = state
        && let Some(e) = list.iter().find(|e| {
            e.get("selector")
                .and_then(|x| x.get("id"))
                .and_then(Value::as_str)
                == Some(s)
        })
    {
        return props(e);
    }
    list.iter()
        .find(|e| e.get("selector").is_none_or(Value::is_null))
        .and_then(props)
}

/// The field of `{"expr": {"Measure" | "Aggregation": …}}`; other expressions are not bound.
fn expr_field(prop: Option<&Value>) -> Option<FieldRef> {
    let e = prop?.get("expr")?;
    let f = crate::preview::own::named(Some(e));
    matches!(f, FieldRef::Measure { .. } | FieldRef::Aggregation { .. }).then_some(f)
}

/// Every measure-bound property of `v`, in a stable order.
pub(crate) fn fields(v: &Visual) -> Vec<(Slot, FieldRef)> {
    let mut out = Vec::new();
    let objects = v.visual_extra.get("objects");
    let container = v.visual_extra.get("visualContainerObjects");
    let ty = v.visual_type.as_deref().unwrap_or("");
    if ty.eq_ignore_ascii_case("textbox") {
        for e in objects
            .and_then(|o| o.get("values"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(id) = e
                .get("selector")
                .and_then(|s| s.get("id"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            if let Some(f) = expr_field(e.get("properties").and_then(|p| p.get("expr"))) {
                out.push((Slot::Run(id.to_string()), f));
            }
        }
    }
    if ty.eq_ignore_ascii_case("actionButton") {
        if let Some(f) = expr_field(entry(objects, "text", Some("default")).and_then(|t| t.get("text"))) {
            out.push((Slot::ButtonText, f));
        }
        let fill = entry(objects, "fill", Some("default"))
            .and_then(|f| f.get("fillColor"))
            .and_then(|c| c.get("solid"))
            .and_then(|s| s.get("color"));
        if let Some(f) = expr_field(fill) {
            out.push((Slot::ButtonFill, f));
        }
    }
    // a button's, image's or shape's conditional action destination and tooltip
    if let Some(link) = entry(container, "visualLink", None).or_else(|| entry(objects, "visualLink", None)) {
        for prop in ["navigationSection", "drillthroughSection", "bookmark", "webUrl"] {
            if let Some(f) = expr_field(link.get(prop)) {
                out.push((Slot::ActionDestination, f));
                break;
            }
        }
        if let Some(f) = expr_field(link.get("tooltip")) {
            out.push((Slot::ActionTooltip, f));
        }
    }
    // constant lines that follow a measure
    for object in ["y1AxisReferenceLine", "xAxisReferenceLine"] {
        for e in objects
            .and_then(|o| o.get(object))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(f) = expr_field(e.get("properties").and_then(|p| p.get("value")))
                && matches!(f, FieldRef::Measure { .. })
            {
                out.push((Slot::RefLine(crate::refs::field_text(&f)), f));
            }
        }
    }
    // axis bounds that follow a measure
    for (object, property, axis, key) in AXIS_BOUNDS {
        if let Some(f) = entry(objects, object, None).and_then(|e| expr_field(e.get(*property)))
            && matches!(f, FieldRef::Measure { .. })
        {
            out.push((Slot::AxisBound(axis, key), f));
        }
    }
    // a new card's reference labels
    if ty.eq_ignore_ascii_case("cardVisual") {
        for (k, (_, f, detail)) in ref_labels(objects).into_iter().enumerate() {
            out.push((Slot::RefLabel(k, false), f));
            if let Some(d) = detail {
                out.push((Slot::RefLabel(k, true), d));
            }
        }
    }
    if ty.eq_ignore_ascii_case("decompositionTreeVisual") {
        let colour = entry(objects, "dataBars", None)
            .and_then(|e| e.get("positiveBarColor"))
            .and_then(|c| c.get("solid"))
            .and_then(|s| s.get("color"));
        if let Some(f) = expr_field(colour) {
            out.push((Slot::DecompBarColor, f));
        }
    }
    if let Some(d) = crate::chart_pack::def_of_type(ty) {
        for (object, property, f) in crate::bvis::whole_color_measures(d.kind, v) {
            if let Some(key) = crate::chart_pack::option_key(d, object, property) {
                out.push((Slot::PackColor(key), f));
            }
        }
    }
    for (slot, object) in [(Slot::Title, "title"), (Slot::Subtitle, "subTitle")] {
        let text = entry(container, object, None)
            .or_else(|| entry(objects, object, None))
            .and_then(|t| t.get("text"));
        if let Some(f) = expr_field(text) {
            out.push((slot, f));
        }
    }
    out.truncate(MAX_BOUND);
    out
}

/// The ends of the X axis of `v` that a measure gives: `min` or `max`, and the measure.
pub(crate) fn x_ends(v: &Visual) -> Vec<(&'static str, FieldRef)> {
    let ends = fields(v).into_iter().filter_map(|(slot, f)| match slot {
        Slot::AxisBound("x_axis", key) => Some((key, f)),
        _ => None,
    });
    ends.collect()
}

/// [`fields`] of `v` on page `page`, then the measures that only its phone layout binds
/// (`visual.mobile_format`): what one evaluation gives both.
pub(crate) fn fields_shown(r: &Report, page: &str, v: &Visual) -> Vec<(Slot, FieldRef)> {
    let mut out = fields(v);
    if let Some(doc) = crate::visual_extras::mobile_doc(r, page, &v.name) {
        for (slot, f) in fields(&crate::visual_extras::merged_visual(v, &doc)) {
            if out.len() < MAX_BOUND && !out.iter().any(|(_, x)| *x == f) {
                out.push((slot, f));
            }
        }
    }
    out
}

/// The distinct fields of `bound`, in order (the columns of the synthetic visual).
fn distinct(bound: &[(Slot, FieldRef)]) -> Vec<FieldRef> {
    let mut out: Vec<FieldRef> = Vec::new();
    for (_, f) in bound {
        if !out.contains(f) {
            out.push(f.clone());
        }
    }
    out
}

/// A copy of `v` that binds only its bound measures (one row, no grouping), with its filters.
pub(crate) fn synthetic(v: &Visual, bound: &[(Slot, FieldRef)]) -> Visual {
    let keep_type = crate::preview::filters::is_slicer(v);
    Visual {
        name: v.name.clone(),
        position: v.position,
        visual_type: Some(if keep_type {
            v.visual_type.clone().unwrap_or_default()
        } else {
            "card".to_string()
        }),
        fields: distinct(bound)
            .into_iter()
            .map(|field| FieldBinding {
                display_name: None,
                show_as: None,
                role: "Values".into(),
                field,
            })
            .collect(),
        parent_group: None,
        is_hidden: false,
        filter_config: v.filter_config.clone(),
        visual_extra: Default::default(),
        extra: Default::default(),
    }
}

/// The text of a literal property (`'text'` in an `expr.Literal`, or a plain string).
fn literal_text(v: &Value) -> Option<String> {
    if let Some(t) = v.as_str() {
        return Some(t.to_string());
    }
    let lit = v.pointer("/expr/Literal/Value")?.as_str()?;
    let t = lit.strip_prefix('\'')?.strip_suffix('\'')?;
    Some(t.replace("''", "'"))
}

/// A field's display name: a measure's name, an aggregation's column.
fn field_name(f: &FieldRef) -> String {
    match f {
        FieldRef::Measure { measure, .. } => measure.clone(),
        FieldRef::Aggregation { column, .. } | FieldRef::Column { column, .. } => column.clone(),
        FieldRef::Other { .. } => String::new(),
    }
}

/// The model's culture (for formatting bound numbers and dates), en-US by default.
fn locale(model: Option<&SemanticModel>) -> &'static bicraft_locale::Locale {
    model
        .and_then(|m| m.culture.as_deref())
        .and_then(bicraft_locale::Locale::find)
        .unwrap_or_else(bicraft_locale::Locale::en_us)
}

fn format_string(model: Option<&SemanticModel>, f: &FieldRef) -> Option<String> {
    let FieldRef::Measure { table, measure } = f else {
        return None;
    };
    let m = model?;
    let find = |t: Option<&str>| {
        m.tables
            .iter()
            .filter(|x| t.is_none_or(|t| x.name.eq_ignore_ascii_case(t)))
            .flat_map(|x| &x.measures)
            .find(|x| x.name.eq_ignore_ascii_case(measure))
    };
    find(Some(table)).or_else(|| find(None))?.format_string.clone()
}

/// A bound value as display text, formatted with the measure's format string (its dynamic one
/// evaluated in the visual's filter context).
fn display(v: &Value, fmt: Option<&str>, loc: &bicraft_locale::Locale) -> String {
    use bicraft_locale::vb;
    let f = fmt.unwrap_or("");
    let t = match v {
        Value::Null => String::new(),
        Value::Bool(b) => vb::format(vb::Value::Bool(*b), f, loc).unwrap_or_else(|| b.to_string()),
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(0.0);
            // (commas after the decimals scale it too, as in every value the page draws)
            vb::format(vb::Value::Number(x), &bicraft_render::scale_commas(f), loc)
                .unwrap_or_else(|| bicraft_locale::number::general(x, '.'))
        }
        Value::String(s) if !f.is_empty() && vb::is_date_format(f) => {
            match crate::preview::filters::parse_as_of(s) {
                Ok(x) => vb::format(vb::Value::Date(x), f, loc).unwrap_or_else(|| s.clone()),
                Err(_) => s.clone(),
            }
        }
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    t.chars().take(MAX_TEXT).collect()
}

/// Puts the bound values of `v` (`data`: the synthetic visual's `visual.data`, `None` when it
/// was not computed) into its snapshot object `o`. `asked`: the values `data` was asked for, those of
/// `v` among them ([`fields`], [`fields_shown`]).
pub(crate) fn apply(
    o: &mut Map<String, Value>,
    v: &Visual,
    asked: &[(Slot, FieldRef)],
    data: Option<&Value>,
    model: Option<&SemanticModel>,
) {
    let bound = fields(v);
    if bound.is_empty() {
        return;
    }
    let columns = distinct(asked);
    if data.is_none() {
        // left to a later snapshot (`watch::data_pending`)
        o.insert("bound_pending".into(), json!(true));
    }
    if data.is_some_and(|d| d.get("kept").is_some()) {
        // from an earlier session, until this one evaluates them
        o.insert("bound_kept".into(), json!(true));
    }
    let row = data
        .filter(|d| d.get("status").and_then(Value::as_str) == Some("ok"))
        .and_then(|d| d.get("rows"))
        .and_then(Value::as_array)
        .and_then(|r| r.first())
        .and_then(Value::as_array);
    let reason = match data {
        None => Some("the bound values were not computed within the time budget".to_string()),
        Some(d) if row.is_none() && d.get("status").and_then(Value::as_str) == Some("ok") => None,
        Some(d) if row.is_none() => Some(format!(
            "bound measure not evaluated: {}",
            d.get("reason").and_then(Value::as_str).unwrap_or("no data")
        )),
        Some(_) => None,
    };
    let loc = locale(model);
    let value_of = |f: &FieldRef| -> Value {
        let i = columns.iter().position(|c| c == f);
        row.and_then(|r| i.and_then(|i| r.get(i)))
            .cloned()
            .unwrap_or(Value::Null)
    };
    for (slot, f) in &bound {
        let raw = value_of(f);
        let own = data.zip(columns.iter().position(|c| c == f));
        let fs = own
            .and_then(|(d, i)| crate::preview::own_format(d, 0, i))
            .map(str::to_string)
            .or_else(|| format_string(model, f))
            // (the model has none of a measure of the report: the data does)
            .or_else(|| {
                let (d, i) = own?;
                let of = d.get("columns")?.get(i)?.get("format_string")?;
                Some(of.as_str()?.to_string())
            });
        let text = display(&raw, fs.as_deref(), loc);
        match slot {
            Slot::Run(id) => {
                let runs = o
                    .get_mut("text")
                    .and_then(|t| t.get_mut("paragraphs"))
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.get_mut("runs").and_then(Value::as_array_mut))
                    .flatten();
                for r in runs {
                    if r.get("bound").and_then(Value::as_str) == Some(id.as_str())
                        && let Some(r) = r.as_object_mut()
                    {
                        r.insert("text".into(), json!(text));
                        // the number and its format string too: the renderer writes it again
                        // in the culture it draws in (`format_culture`)
                        if raw.is_number() {
                            r.insert("value".into(), raw.clone());
                            if let Some(fs) = &fs {
                                r.insert("format".into(), json!(fs));
                            }
                        }
                    }
                }
            }
            Slot::ButtonText | Slot::ButtonFill => {
                let b = o.entry("button").or_insert_with(|| Value::Object(Map::new()));
                if let Some(b) = b.as_object_mut() {
                    if *slot == Slot::ButtonText {
                        b.insert("text".into(), json!(text));
                    } else if text.starts_with('#') && text.len() <= 9 {
                        b.insert("fill".into(), json!(text));
                    }
                }
            }
            Slot::ActionDestination | Slot::ActionTooltip => {
                let key = if *slot == Slot::ActionDestination {
                    "dynamic_destination"
                } else {
                    "dynamic_tooltip"
                };
                let a = o.entry("action").or_insert_with(|| Value::Object(Map::new()));
                if let Some(a) = a.as_object_mut() {
                    a.insert(key.into(), json!(text));
                }
            }
            Slot::RefLine(m) => {
                let lines = o
                    .get_mut("format")
                    .and_then(|f| f.get_mut("reference_lines"))
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten();
                for l in lines {
                    if l.get("value_measure").and_then(Value::as_str) == Some(m.as_str())
                        && let Some(l) = l.as_object_mut()
                    {
                        match raw.as_f64().filter(|x| x.is_finite()) {
                            Some(x) => {
                                l.insert("value".into(), json!(x));
                            }
                            // a blank measure draws no line
                            None => {
                                l.remove("value");
                            }
                        }
                    }
                }
            }
            Slot::AxisBound(axis, key) => {
                let f = o.entry("format").or_insert_with(|| Value::Object(Map::new()));
                let a = f.as_object_mut().map(|f| {
                    f.entry(axis.to_string())
                        .or_insert_with(|| Value::Object(Map::new()))
                });
                if let Some(a) = a.and_then(Value::as_object_mut) {
                    // a blank measure leaves the bound automatic
                    match raw.as_f64().filter(|x| x.is_finite()) {
                        Some(x) => a.insert(key.to_string(), json!(x)),
                        None => a.remove(*key),
                    };
                }
            }
            Slot::RefLabel(k, detail) => {
                let objects = v.visual_extra.get("objects");
                let labels = ref_labels(objects);
                let Some((sel, f, _)) = labels.get(*k) else {
                    continue;
                };
                // a visual without format options has `format: null`
                let fmt = o.entry("format").or_insert(Value::Null);
                if fmt.is_null() {
                    *fmt = Value::Object(Map::new());
                }
                let card = fmt.as_object_mut().map(|f| {
                    let c = f.entry("card").or_insert(Value::Null);
                    if c.is_null() {
                        *c = Value::Object(Map::new());
                    }
                    c
                });
                let list = card.and_then(Value::as_object_mut).map(|c| {
                    c.entry("reference_labels")
                        .or_insert_with(|| Value::Array(Vec::new()))
                });
                let Some(list) = list.and_then(Value::as_array_mut) else {
                    continue;
                };
                while list.len() <= *k {
                    list.push(Value::Object(Map::new()));
                }
                let Some(item) = list.get_mut(*k).and_then(Value::as_object_mut) else {
                    continue;
                };
                if *detail {
                    item.insert("detail".into(), json!(text));
                } else {
                    // its title: `referenceLabelTitle.titleText`, else the measure's name
                    let title = same_selector(objects, "referenceLabelTitle", sel.as_ref())
                        .and_then(|t| t.get("titleText"))
                        .and_then(literal_text)
                        .unwrap_or_else(|| field_name(f));
                    item.insert("title".into(), json!(title));
                    item.insert("value".into(), json!(text));
                }
            }
            Slot::DecompBarColor => {
                let options = o
                    .get_mut("data")
                    .and_then(|d| d.get_mut("decomp"))
                    .and_then(|d| d.get_mut("options"))
                    .and_then(Value::as_object_mut);
                if let Some(options) = options
                    && text.starts_with('#')
                    && text.len() <= 9
                {
                    let bars = options
                        .entry("dataBars")
                        .or_insert_with(|| Value::Object(Map::new()));
                    if let Some(bars) = bars.as_object_mut() {
                        bars.insert("positiveBarColor".into(), json!(text));
                    }
                }
            }
            Slot::PackColor(key) => {
                let options = o
                    .get_mut("chart_pack")
                    .and_then(|c| c.get_mut("options"))
                    .and_then(Value::as_object_mut);
                if let Some(options) = options
                    && bicraft_render::bvis::is_color(&text)
                {
                    options.insert((*key).into(), json!(text));
                }
            }
            Slot::Title => {
                o.insert("title".into(), json!(text));
            }
            Slot::Subtitle => {
                if let Some(s) = o
                    .get_mut("format")
                    .and_then(|f| f.get_mut("subtitle"))
                    .and_then(Value::as_object_mut)
                {
                    s.insert("text".into(), json!(text));
                }
            }
        }
    }
    if let Some(r) = reason {
        o.insert("preview_reason".into(), json!(r));
    }
    // values without a filter that could not be read: said as beside a visual's own figures
    if let Some(d) = data.filter(|d| d.get("filters_ignored") == Some(&Value::Bool(true))) {
        o.insert("filters_ignored".into(), json!(true));
        let why = d.get("filters_ignored_reason").cloned();
        o.insert("filters_ignored_reason".into(), why.unwrap_or(Value::Null));
    }
}
