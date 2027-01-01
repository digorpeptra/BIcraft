//! Calculation groups over a DirectQuery table's groups (G1096, BIcraft's own design, `preview_dq_agg.rs` and
//! docs/formats/model-objects.md "Calculation groups from the groups").
//!
//! Role: convert measure query (direct-query)
//!
//! A calculation item changes a reference to a measure into its own expression, whose `SELECTEDMEASURE()` is the measure. Over the
//! copy of the model that holds the groups it does the same of the measures as the groups give them, as long as what the
//! item itself reads is in the groups too. So the expression of each item becomes, for the time it is read, a hidden measure
//! ([`with_measures`]): `preview_dq_composite.rs` takes it apart as any other, and its aggregates come with the groups. It then goes
//! back to its item ([`put_back`]).
//!
//! Where nothing of a visual says a calculation group ([`apply`]), no item applies and the visual is asked as in a model without.

use bicraft_dax::TokenKind;
use bicraft_model::{Measure, NameCase, SemanticModel, Table};
use bicraft_report::Visual;
use serde_json::{Value, json};

use super::super::super::filters::{Applied, CmpOp, Cond, Item, Operand, Val};
use super::super::super::general::formats;
use super::super::reached_measures;
use super::{Reading, composite};
use crate::model_props::FORMAT_STRING_DEFINITION;

/// What the names of the hidden measures start with: no name a model has.
const PREFIX: &str = "\u{1}item ";
/// The expressions of a calculation group that are no item's.
const SELECTIONS: [&str; 2] = ["noSelectionExpression", "multipleOrEmptySelectionExpression"];

/// Whether `t` is the table of a calculation group.
pub(super) fn is_group(t: &Table) -> bool {
    t.extra.contains_key("calculationGroup")
}

/// Whether `m` is one of [`with_measures`]'s.
pub(super) fn is_item(m: &Measure) -> bool {
    m.name.starts_with(PREFIX)
}

/// Whether a calculation group may change a value of `v` under `applied`: one applies while nothing is selected in it, or the
/// visual, its filters or a measure they reach names one.
pub(in super::super) fn apply(model: &SemanticModel, v: &Visual, applied: &Applied) -> bool {
    let groups: Vec<&Table> = model.tables.iter().filter(|t| is_group(t)).collect();
    if groups.is_empty() {
        return false;
    }
    let unfiltered = |t: &&Table| {
        t.extra
            .get("calculationGroup")
            .is_some_and(|g| g.get("noSelectionExpression").is_some())
    };
    groups.iter().any(unfiltered) || named(model, &groups, v, applied)
}

/// Whether the DAX `dax` names one of `groups`.
fn names(dax: &str, groups: &[&Table]) -> bool {
    bicraft_dax::tokenize(dax).iter().any(|t| match &t.kind {
        TokenKind::Ident(n) | TokenKind::QuotedTable(n) => groups.iter().any(|g| g.name.same_name(n)),
        _ => false,
    })
}

/// Whether `v`, its filters `applied` or a measure they reach names one of `groups`.
fn named(model: &SemanticModel, groups: &[&Table], v: &Visual, applied: &Applied) -> bool {
    let named = format!("{} {applied:?}", serde_json::to_string(v).unwrap_or_default()).to_lowercase();
    let quoted = |t: &&Table| {
        let name = t.name.to_lowercase();
        // (a filter is shown as Rust writes a text, a field as JSON does)
        named.contains(&serde_json::to_string(&name).unwrap_or_default())
            || named.contains(&format!("{name:?}"))
    };
    // (a function of the model may name one)
    let calls = |dax: &str| {
        !matches!(
            crate::udf::expand_calls(model, dax),
            std::borrow::Cow::Borrowed(_)
        )
    };
    groups.iter().any(quoted)
        || reached_measures(model, &named, &[])
            .iter()
            .any(|dax| names(dax, groups) || calls(dax))
}

/// The expressions of the items of `t`, and of what applies to none or to several, each with its place.
fn places(t: &Table) -> Vec<String> {
    let Some(g) = t.extra.get("calculationGroup") else {
        return Vec::new();
    };
    let items = g.get("calculationItems").and_then(Value::as_array);
    let mut out: Vec<String> = (0..items.map_or(0, Vec::len))
        .map(|i| format!("/calculationItems/{i}"))
        .collect();
    let others = SELECTIONS.iter().filter(|k| g.get(**k).is_some());
    out.extend(others.map(|k| format!("/{k}")));
    out
}

/// `model` with the expressions of its calculation groups as hidden measures; `None` when the format of one needs more than what
/// the cell shows.
///
/// An item that the filters of the visual leave out, where nothing else names its group, is not read: in its place stands an error,
/// by which an evaluation that came to it after all would be void.
pub(super) fn with_measures(model: &SemanticModel, v: &Visual, applied: &Applied) -> Option<SemanticModel> {
    let mut out = model.clone();
    for t in &mut out.tables {
        let mut added = Vec::new();
        let chosen = chosen(model, t, v, applied);
        for at in places(t) {
            let d = t.extra.get_mut("calculationGroup")?.pointer_mut(&at)?;
            let named = d.get("name").and_then(Value::as_str).unwrap_or_default();
            if at.starts_with("/calculationItems")
                && chosen
                    .as_ref()
                    .is_some_and(|c| !c.contains(&named.to_lowercase()))
            {
                d["expression"] = json!("ERROR(\"bicraft\")");
                continue;
            }
            let text = formats::definition_text(model, d)?;
            if let Some(f) = d.get(FORMAT_STRING_DEFINITION)
                && !reads_nothing(model, &formats::definition_text(model, f)?)
            {
                return None;
            }
            added.push(Measure {
                name: format!("{PREFIX}{}\u{1}{at}", t.name),
                expression: text,
                is_hidden: true,
                ..Measure::default()
            });
        }
        t.measures.append(&mut added);
    }
    // (the format of a measure, asked of the groups, is a reference that an item would change)
    let reads = |m: &Measure| {
        m.extra.get(FORMAT_STRING_DEFINITION).is_some_and(|d| {
            !formats::definition_text(model, d).is_some_and(|text| reads_nothing(model, &text))
        })
    };
    let shown = model.tables.iter().flat_map(|t| &t.measures);
    (!shown.filter(|m| super::formats::shows(v, &m.name)).any(reads)).then_some(out)
}

/// The expressions of a calculation group, those of its formats among them.
fn written(model: &SemanticModel, group: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut left = vec![group];
    while let Some(v) = left.pop() {
        match v {
            Value::Object(o) => {
                out.extend(formats::definition_text(model, v));
                left.extend(o.values());
            }
            Value::Array(a) => left.extend(a),
            _ => {}
        }
    }
    out
}

/// The items of the group `t`, in lower case, that the filters on its items keep; `None`: they do not say, or something else names
/// the group.
fn chosen(model: &SemanticModel, t: &Table, v: &Visual, applied: &Applied) -> Option<Vec<String>> {
    let is_name = |o: &Operand| match o {
        Operand::Col { table, column } if t.name.same_name(table) => t
            .columns
            .iter()
            .any(|c| c.name.same_name(column) && c.source_column.as_deref().is_some_and(|s| s == "Name")),
        _ => false,
    };
    let text = |v: &Val| match v {
        Val::Text(t) => Some(t.to_lowercase()),
        _ => None,
    };
    let mut kept: Option<Vec<String>> = None;
    let mut others = applied.clone();
    others.items.clear();
    for it in &applied.items {
        let named = match it {
            Item::Cond(Cond::Cmp {
                op: CmpOp::Eq,
                left,
                right,
            }) if is_name(left) => Some(vec![text(right)?]),
            Item::Cond(Cond::In { exprs, rows }) if matches!(exprs.as_slice(), [e] if is_name(e)) => Some(
                rows.iter()
                    .map(|r| text(r.first()?))
                    .collect::<Option<Vec<_>>>()?,
            ),
            _ => None,
        };
        match named {
            Some(named) => kept = Some(kept.unwrap_or_default().into_iter().chain(named).collect()),
            None => others.items.push(it.clone()),
        }
    }
    let of_items = || {
        let groups = model
            .tables
            .iter()
            .filter_map(|t| t.extra.get("calculationGroup"));
        groups
            .flat_map(|g| written(model, g))
            .any(|dax| names(&dax, &[t]))
    };
    // (its own filters are among those applied)
    let shown = Visual {
        filter_config: None,
        ..v.clone()
    };
    kept.filter(|_| !named(model, &[t], &shown, &others) && !of_items())
}

/// Whether the format string expression `text` reads the value it writes at most.
fn reads_nothing(model: &SemanticModel, text: &str) -> bool {
    formats::reads_value_only(text)
        || composite::read(model, &[("", text)], &[], None, Reading::Groups).is_some_and(|c| {
            c.measures.len() == 1
                && c.leaves.is_empty()
                && c.columns.is_empty()
                && c.tables.is_empty()
                && c.rows.is_empty()
                && c.sets.is_empty()
        })
}

/// Whether an item of `model` writes its values its own way.
pub(super) fn has_formats(model: &SemanticModel) -> bool {
    model.tables.iter().any(|t| {
        places(t).iter().any(|at| {
            t.extra
                .get("calculationGroup")
                .and_then(|g| g.pointer(at))
                .is_some_and(|d| d.get(FORMAT_STRING_DEFINITION).is_some())
        })
    })
}

/// The expressions of the hidden measures of `model`, as they now are, back in their calculation groups.
pub(super) fn put_back(model: &mut SemanticModel) {
    for t in &mut model.tables {
        let (items, own): (Vec<Measure>, Vec<Measure>) =
            std::mem::take(&mut t.measures).into_iter().partition(is_item);
        t.measures = own;
        for m in items {
            if let Some(at) = m.name.rsplit_once('\u{1}').map(|(_, at)| at)
                && let Some(d) = t
                    .extra
                    .get_mut("calculationGroup")
                    .and_then(|g| g.pointer_mut(at))
            {
                d["expression"] = json!(m.expression);
            }
        }
    }
}
