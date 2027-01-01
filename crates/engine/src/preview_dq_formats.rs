//! Dynamic format strings over a DirectQuery table's groups (G345, `preview_dq_agg.rs`): the
//! format string expression of each measure of a visual, written as a measure of its own, so the
//! aggregates it reads come with the visual's groups instead of the table's rows.
//! Role: convert measure query (direct-query)
//!
//! `IF(SELECTEDVALUE(Sales[Unit]) = "kg", "0 ""kg""", …)` or `IF([Units] > 100, …)` over `[Qty]`
//! becomes a hidden measure whose `SELECTEDMEASURE()` is `[Qty]`, and `[Qty]`'s expression that
//! measure's reference: `preview_dq_composite.rs` takes it apart as any other. An expression that
//! reads the value alone needs nothing of the source and stays as it is.

use bicraft_dax::TokenKind;
use bicraft_model::{Measure, SemanticModel};
use bicraft_report::{FieldRef, Visual};
use serde_json::{Value, json};

use super::super::super::general::formats;
use crate::model_props::FORMAT_STRING_DEFINITION;

/// What the names of the hidden measures start with: no name a model has.
const PREFIX: &str = "\u{1}format ";

/// Whether `m` is one of [`with_measures`]'s.
pub(super) fn is_format(m: &Measure) -> bool {
    m.name.starts_with(PREFIX)
}

/// Whether a measure `v` shows has a dynamic format string.
pub(super) fn has_any(model: &SemanticModel, v: &Visual) -> bool {
    model
        .tables
        .iter()
        .flat_map(|t| t.measures.iter())
        .any(|m| m.extra.contains_key(FORMAT_STRING_DEFINITION) && shows(v, &m.name))
}

pub(super) fn shows(v: &Visual, name: &str) -> bool {
    v.fields
        .iter()
        .any(|b| matches!(&b.field, FieldRef::Measure { measure, .. } if measure.eq_ignore_ascii_case(name)))
}

/// `model` with the format string expressions of the measures `v` shows as hidden measures;
/// `None` when one asks for more of the measure than its value.
pub(super) fn with_measures(model: &SemanticModel, v: &Visual) -> Option<SemanticModel> {
    let mut out = model.clone();
    for t in &mut out.tables {
        let mut added = Vec::new();
        for m in &mut t.measures {
            if !shows(v, &m.name) {
                continue;
            }
            let Some(d) = m.extra.get_mut(FORMAT_STRING_DEFINITION) else {
                continue;
            };
            let text = formats::definition_text(model, d)?;
            if formats::reads_value_only(&text) {
                continue;
            }
            let name = format!("{PREFIX}{}", m.name);
            added.push(Measure {
                name: name.clone(),
                expression: of_measure(&text, &m.name)?,
                is_hidden: true,
                ..Measure::default()
            });
            *d = json!({"expression": format!("[{}]", name.replace(']', "]]"))});
        }
        t.measures.append(&mut added);
    }
    Some(out)
}

/// `text` with every `SELECTEDMEASURE()` a reference to measure `name`; `None` when it reads the
/// measure's name or format, which a reference does not give.
fn of_measure(text: &str, name: &str) -> Option<String> {
    let tokens = bicraft_dax::tokenize(text);
    let reference = format!("[{}]", name.replace(']', "]]"));
    let mut out = String::with_capacity(text.len());
    let mut done = 0usize;
    for (i, t) in tokens.iter().enumerate() {
        let TokenKind::Ident(word) = &t.kind else {
            continue;
        };
        match word.to_ascii_uppercase().as_str() {
            "SELECTEDMEASURE" => {
                let kind = |k: usize| tokens.get(i.checked_add(k)?).map(|t| &t.kind);
                if kind(1) != Some(&TokenKind::LParen) || kind(2) != Some(&TokenKind::RParen) {
                    return None;
                }
                out.push_str(text.get(done..t.span.start)?);
                out.push_str(&reference);
                done = tokens.get(i.checked_add(2)?)?.span.end;
            }
            "SELECTEDMEASURENAME" | "ISSELECTEDMEASURE" | "SELECTEDMEASUREFORMATSTRING" => return None,
            _ => {}
        }
    }
    out.push_str(text.get(done..)?);
    Some(out)
}

/// The mark of the data [`super::compute`] gave the formats of (`true`), which
/// `preview_eval_formats.rs` takes off.
pub(in super::super::super) const DONE: &str = "formats_done";

/// Marks `d`, whose formats were read from the groups; unless one could not be: then none is
/// kept, and the rows give them.
pub(super) fn settle(d: &mut Value) {
    let Some(o) = d.as_object_mut() else {
        return;
    };
    if o.remove("formats_reason").is_some() {
        o.remove("formats");
    } else {
        o.insert(DONE.into(), json!(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_measure_becomes_the_measure_and_its_name_is_refused() {
        let of = |t: &str| of_measure(t, "A]b");
        assert_eq!(
            of("IF( selectedmeasure ( ) > 1, \"SELECTEDMEASURE()\", SELECTEDMEASURE() & \"\")").as_deref(),
            Some("IF( [A]]b] > 1, \"SELECTEDMEASURE()\", [A]]b] & \"\")")
        );
        assert_eq!(of("IF(SELECTEDMEASURENAME() = \"x\", \"0\")"), None);
    }
}
