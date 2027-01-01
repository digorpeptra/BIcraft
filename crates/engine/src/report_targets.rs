//! `report.validate`: what a report points at that its file does not hold, and settings that show
//! nothing.
//!
//! - A button, image or shape whose action names a page or a bookmark the report lacks, or nothing at
//!   all; a tooltip page that is gone.
//! - A picture or a theme the file does not hold; a visual type neither built in nor in the file.
//! - A chart without a field, a sum over a text, a colour that is none, an axis that starts above its
//!   end, a report whose pages are all hidden.
//!
//! All are warnings: Desktop opens the report. Every place read is a literal of the file; one that
//! takes its value from a measure is left alone.
//!
//! Role: validate report bookmark png

use std::collections::HashSet;

use bicraft_dax::ModelIndex;
use bicraft_model::{DataType, SemanticModel};
use bicraft_report::{FieldRef, Report, Visual};
use serde_json::{Map, Value, json};

use crate::edit::dax_column;
use crate::refs::raw_documents_ref;
use crate::report_checks::Issue;

/// Deepest JSON nesting walked.
const MAX_DEPTH: usize = 128;

/// The text of a literal (`{"expr": {"Literal": {"Value": "'x'"}}}`), quotes left out.
fn literal(v: Option<&Value>) -> Option<&str> {
    let s = v?.pointer("/expr/Literal/Value")?.as_str()?;
    Some(
        s.strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .unwrap_or(s),
    )
}

/// The properties of the entries of `object`, those of a state or a series left out.
fn entries<'a>(v: &'a Visual, part: &str, object: &str) -> impl Iterator<Item = &'a Map<String, Value>> {
    v.visual_extra
        .get(part)
        .and_then(|o| o.get(object)?.as_array())
        .into_iter()
        .flatten()
        .filter(|e| e.get("selector").is_none_or(Value::is_null))
        .filter_map(|e| e.get("properties")?.as_object())
}

pub(crate) fn validation_issues(model: Option<&SemanticModel>, r: &Report) -> Vec<Issue> {
    let mut out = Vec::new();
    let resources = crate::images::Lookup::new(r);
    let names = model.map(ModelIndex::new);
    if let Some(name) = r
        .theme_collection
        .as_ref()
        .and_then(|t| t.pointer("/customTheme/name")?.as_str())
        && !crate::theme_edit::has_custom_theme(r, name)
    {
        out.push((
            false,
            json!({"part": "theme"}),
            format!("the report's theme `{name}` is not in the file: the report is drawn without it"),
        ));
    }
    if r.pages.len() > 1
        && r.pages
            .iter()
            .all(|p| p.visibility.as_deref() == Some("HiddenInViewMode"))
    {
        out.push((
            false,
            json!({}),
            "every page is hidden: a reader finds none to open".into(),
        ));
    }
    for page in &r.pages {
        for v in &page.visuals {
            let mut found = Vec::new();
            action(r, v, &mut found);
            fields(names.as_ref(), r, v, &mut found);
            for o in entries(v, "visualContainerObjects", "visualTooltip") {
                if let Some(to) = literal(o.get("section")).filter(|t| !t.is_empty() && !has_page(r, t)) {
                    found.push(format!("its tooltip page `{to}` does not exist"));
                }
            }
            let at = json!({"page": page.display_name, "visual": v.name});
            out.extend(found.into_iter().map(|m| (false, at.clone(), m)));
        }
    }
    for (loc, doc) in raw_documents_ref(r) {
        if loc.part.starts_with("bookmark") {
            continue;
        }
        let mut found = Vec::new();
        walk(doc, MAX_DEPTH, &resources, &mut found);
        let mut seen = HashSet::new();
        for m in found {
            if seen.insert(m.clone()) {
                out.push((false, loc.to_json(), m));
            }
        }
    }
    out
}

fn has_page(r: &Report, name: &str) -> bool {
    r.pages.iter().any(|p| p.name.eq_ignore_ascii_case(name))
}

/// What a click on `v` leads to.
fn action(r: &Report, v: &Visual, out: &mut Vec<String>) {
    let mut found =
        entries(v, "visualContainerObjects", "visualLink").chain(entries(v, "objects", "visualLink"));
    let Some(o) = found.next() else { return };
    if literal(o.get("show")) == Some("false") {
        return;
    }
    let Some(kind) = literal(o.get("type")) else {
        return;
    };
    let (key, what) = match kind {
        "PageNavigation" => ("navigationSection", "page"),
        "Drillthrough" => ("drillthroughSection", "page"),
        "Bookmark" => ("bookmark", "bookmark"),
        "WebUrl" => ("webUrl", "address"),
        _ => return,
    };
    let target = match o.get(key) {
        Some(x) => match literal(Some(x)) {
            Some(t) => t,
            // the target comes from a field
            None => return,
        },
        None => "",
    };
    let exists = match key {
        "webUrl" => true,
        "bookmark" => r.bookmarks.iter().any(|b| b.name.eq_ignore_ascii_case(target)),
        _ => has_page(r, target),
    };
    if target.trim().is_empty() {
        out.push(format!(
            "a click on it leads nowhere: its {kind} action names no {what}"
        ));
    } else if !exists {
        out.push(format!(
            "a click on it leads nowhere: the {what} `{target}` does not exist"
        ));
    }
}

fn fields(names: Option<&ModelIndex<'_>>, r: &Report, v: &Visual, out: &mut Vec<String>) {
    let Some(name) = v.visual_type.as_deref() else {
        return;
    };
    let known = bicraft_visuals::visual(name);
    if known.is_none()
        && crate::builtin_visuals::find(name).is_none()
        && !crate::custom_visuals::is_listed(r, name)
    {
        out.push(format!(
            "`{name}` is neither a visual of Power BI nor a custom visual of the file: nothing can draw it"
        ));
    }
    if v.fields.is_empty() && !v.is_hidden && known.is_some_and(|k| !k.required_roles.is_empty()) {
        out.push("it has no field: it shows nothing".into());
    }
    for b in &v.fields {
        let FieldRef::Aggregation {
            table,
            column,
            function,
        } = &b.field
        else {
            continue;
        };
        let adds = !matches!(function.as_str(), "Min" | "Max" | "Count" | "CountNonNull");
        let text = names
            .and_then(|m| m.column(table, column))
            .is_some_and(|(_, c)| matches!(c.data_type, DataType::String | DataType::Boolean));
        if adds && text {
            out.push(format!(
                "{function} of {}, which holds no numbers: count it instead",
                dax_column(table, column)
            ));
        }
    }
    if let Some(f) = sorted_by_hidden(v) {
        out.push(format!(
            "it is sorted by {}, which it does not show: nothing on it says the order; sort it by one of its fields \
             (visual.set {{sort}}) or add this one",
            crate::refs::field_text(&f)
        ));
    }
    for axis in ["valueAxis", "categoryAxis"] {
        for o in entries(v, "objects", axis) {
            let end = |k: &str| {
                literal(o.get(k))?
                    .trim_end_matches(['D', 'L', 'M'])
                    .parse::<f64>()
                    .ok()
            };
            if let (Some(a), Some(b)) = (end("start"), end("end"))
                && a >= b
            {
                out.push(format!(
                    "its {axis} starts at {a} and ends at {b}: the start must be under the end"
                ));
            }
        }
    }
}

/// The field that sorts the visual and is none of its own. A column shown with another aggregation, or as a
/// level of a hierarchy or of its dates, counts as shown.
fn sorted_by_hidden(v: &Visual) -> Option<FieldRef> {
    let sorts = crate::visual_props::current_sort(v)?.ok()?;
    let name = |f: &FieldRef| match f {
        FieldRef::Column { table, column } | FieldRef::Aggregation { table, column, .. } => {
            Some((false, table.to_lowercase(), column.to_lowercase()))
        }
        FieldRef::Measure { measure, .. } => Some((true, String::new(), measure.to_lowercase())),
        FieldRef::Other { .. } => None,
    };
    // (a field this does not read may be any column)
    if v.fields.is_empty() || v.fields.iter().any(|b| name(&b.field).is_none()) {
        return None;
    }
    let (f, _) = sorts.into_iter().find(|(f, _)| {
        name(f).is_some_and(|n| !v.fields.iter().any(|b| name(&b.field).as_ref() == Some(&n)))
    })?;
    Some(f)
}

/// Pictures the file does not hold and colours that are none, anywhere under `v`.
fn walk(v: &Value, depth: usize, resources: &crate::images::Lookup<'_>, out: &mut Vec<String>) {
    let Some(left) = depth.checked_sub(1) else {
        return;
    };
    match v {
        Value::Array(items) => items.iter().for_each(|x| walk(x, left, resources, out)),
        Value::Object(o) => {
            if let Some(item) = o.get("ResourcePackageItem")
                && let Some("RegisteredResources") = item.get("PackageName").and_then(Value::as_str)
                && let Some(name) = item.get("ItemName").and_then(Value::as_str)
                && !resources.has("RegisteredResources", name)
            {
                out.push(format!("the picture `{name}` is not in the file"));
            }
            if let Some(c) = literal(o.get("color"))
                && let Some(hex) = c.strip_prefix('#')
                && !(matches!(hex.len(), 3 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                out.push(format!("`{c}` is not a colour (#RRGGBB)"));
            }
            for x in o.values() {
                walk(x, left, resources, out);
            }
        }
        _ => {}
    }
}
