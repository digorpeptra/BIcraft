//! The measures a report has of its own (`report_measures.rs`), as its visuals read them (G1399): bound by a visual, filtering it,
//! sorting or formatting it, they are evaluated as the model's are, over the session's model with them beside its own. The
//! bindings name the report as their source (`SourceRef.Schema`), which the evaluator does not read: they are turned into those
//! of a measure of the model first.
//! Role: evaluate report measure

use std::sync::Arc;

use bicraft_model::{NameCase, SemanticModel};
use bicraft_report::{FieldRef, Visual};
use serde_json::{Value, json};

use super::filters::{Applied, Item, Operand};
use super::{State, model_table};
use crate::Session;

/// Most objects a binding is looked for within.
const MAX_DEPTH: usize = 128;

/// The measure of a report that `raw`, a field as a visual writes it, is: its table and its name.
pub(crate) fn measure_of(raw: &Value) -> Option<(&str, &str)> {
    let m = raw.get("Measure")?;
    let source = m.pointer("/Expression/SourceRef")?;
    source.get("Schema")?;
    Some((source.get("Entity")?.as_str()?, m.get("Property")?.as_str()?))
}

/// The field that `v`, an expression in the formatting of a visual, names: a measure of the report as one of the model.
pub(crate) fn named(v: Option<&Value>) -> FieldRef {
    match bicraft_report::query::field_ref(v) {
        FieldRef::Other { raw } => match measure_of(&raw) {
            Some((table, measure)) => FieldRef::Measure {
                table: table.to_string(),
                measure: measure.to_string(),
            },
            None => FieldRef::Other { raw },
        },
        f => f,
    }
}

/// Whether `v` names a source of the report's own.
fn names_own(v: &Value, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let d = depth.saturating_add(1);
    match v {
        Value::Object(o) => {
            o.get("SourceRef").is_some_and(|s| s.get("Schema").is_some())
                || o.values().any(|x| names_own(x, d))
        }
        Value::Array(l) => l.iter().any(|x| names_own(x, d)),
        _ => false,
    }
}

/// Takes the report out of the sources `v` names, which are then tables of the model.
fn as_the_models(v: &mut Value, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let d = depth.saturating_add(1);
    match v {
        Value::Object(o) => {
            if let Some(s) = o.get_mut("SourceRef").and_then(Value::as_object_mut) {
                s.shift_remove("Schema");
            }
            o.values_mut().for_each(|x| as_the_models(x, d));
        }
        Value::Array(l) => l.iter_mut().for_each(|x| as_the_models(x, d)),
        _ => {}
    }
}

/// `v` with the measures of the report that it reads bound as the model's; `None`: it names none.
pub(crate) fn bound(v: &Visual) -> Option<Visual> {
    let own = |f: &FieldRef| matches!(f, FieldRef::Other { raw } if names_own(raw, 0));
    if !v.fields.iter().any(|b| own(&b.field)) && !v.visual_extra.values().any(|x| names_own(x, 0)) {
        return None;
    }
    let mut out = v.clone();
    for b in &mut out.fields {
        if let FieldRef::Other { raw } = &mut b.field {
            match measure_of(raw) {
                Some((table, measure)) => {
                    b.field = FieldRef::Measure {
                        table: table.to_string(),
                        measure: measure.to_string(),
                    }
                }
                None => as_the_models(raw, 0),
            }
        }
    }
    out.visual_extra.values_mut().for_each(|x| as_the_models(x, 0));
    Some(out)
}

/// Whether `v` shows a measure that only `own` has, bound as one of the model (a title's, a goal line's: `bound_values.rs`).
fn shows(model: &SemanticModel, own: &SemanticModel, v: &Visual) -> bool {
    v.fields.iter().any(|b| match &b.field {
        FieldRef::Measure { measure, .. } => {
            model.measure(measure).is_none() && own.measure(measure).is_some()
        }
        _ => false,
    })
}

/// Whether one of the filters `applied` is on a measure that only `own` has.
fn filters_by(model: &SemanticModel, own: &SemanticModel, applied: &Applied) -> bool {
    let only = |o: &Operand| matches!(o, Operand::Measure { name, .. } if model.measure(name).is_none() && own.measure(name).is_some());
    applied.items.iter().any(|it| match it {
        Item::Cond(c) => c.operands().into_iter().any(only),
        Item::TopN(t) => only(&t.by),
    })
}

/// What `run` gives of `v`, which reads measures of the report or is filtered by one, over the model with them; `None`: it reads
/// none, or they are there already.
pub(super) fn over(
    s: &Session,
    st: &mut State,
    v: &Visual,
    applied: &Applied,
    run: &mut dyn FnMut(&mut State, &Visual) -> Value,
) -> Option<Value> {
    if st.own_lent {
        return None;
    }
    let own = st.own_model(s)?;
    let bound = bound(v);
    let model = s.model.as_ref()?;
    if bound.is_none() && !filters_by(model, &own, applied) && !shows(model, &own, v) {
        return None;
    }
    // (a model made for the caller's roles has them, `preview_rls_groups.rs`)
    let lend = st.dq_model.is_none();
    if lend {
        st.dq_model = Some(Arc::clone(&own));
        st.dq_seen = Some(Arc::clone(&own));
        st.dq_measures = true;
    }
    st.own_lent = true;
    let v = bound.as_ref().unwrap_or(v);
    let mut d = run(st, v);
    st.own_lent = false;
    if lend {
        st.dq_model = None;
        st.dq_seen = None;
        st.dq_measures = false;
    }
    formats(v, s.model.as_ref()?, &own, &mut d);
    Some(d)
}

/// Gives the columns of `d`, the data of `v`, that are measures of the report their format: the model, where the others' is looked
/// for, has none of them.
fn formats(v: &Visual, model: &SemanticModel, own: &SemanticModel, d: &mut Value) {
    let columns = d.get_mut("columns").and_then(Value::as_array_mut);
    for (c, b) in columns.into_iter().flatten().zip(&v.fields) {
        let FieldRef::Measure { table, measure } = &b.field else {
            continue;
        };
        if model.measure(measure).is_some() {
            continue;
        }
        let of = model_table(own, table).and_then(|t| t.measures.iter().find(|m| m.name.same_name(measure)));
        if let (Some(f), Some(c)) = (of.and_then(|m| m.format_string.as_deref()), c.as_object_mut()) {
            c.entry("format_string").or_insert_with(|| json!(f));
        }
    }
}

impl State {
    /// The session's model with the measures of its report; `None`: the report has none.
    fn own_model(&mut self, s: &Session) -> Option<Arc<SemanticModel>> {
        let made = self.own_model.get_or_insert_with(|| {
            let of = crate::report_measures::beside(s)?;
            Some(Arc::new(of))
        });
        made.clone()
    }
}
