//! The measures of a report as the commands that edit its visuals read and write them (G1453): a filter, a sort, a rule or a
//! title names one as `[Name]`, as it does a measure of the model, and it is written with the report as its source
//! (`SourceRef.Schema`, or `Schema` in the entry of `From` its alias names: both are in the published `semanticQuery` schema).
//!
//! An edit is made on a copy where these measures are the model's ([`edited`], [`edited_json`]), over the model with them; what
//! it wrote of them then gets its source. So no command has a case for them. Filters, sorts and rules already in a file are read
//! alike whatever the source of the measure (`visual_props::field_from_json`).
//! Role: convert report measure

use bicraft_model::{Annotation, NameCase, SemanticModel};
use bicraft_report::{FieldRef, Report, Visual};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::report_measures::{ReportMeasure, binding, extended_model, hidden, report_measures};
use crate::visual_props::alias_for;

/// Most objects an expression is looked for within.
const MAX_DEPTH: usize = 128;
/// The mark of a model made of a report's measures alone, for a session without a model. It is never written.
const ALONE: &str = "BIcraft_NoModel";

/// The measures a report has of its own, that no measure of the model hides.
pub(crate) struct Own {
    /// The session's model with them, or them alone ([`alone`]).
    model: SemanticModel,
    measures: Vec<ReportMeasure>,
}

/// Whether `m` is no model, but the measures of a report whose session has none: any other field is then not checked.
pub(crate) fn alone(m: &SemanticModel) -> bool {
    m.annotations.iter().any(|a| a.name == ALONE)
}

impl Own {
    /// The measures of `r` beside `model`; `None`: it has none to read.
    pub(crate) fn of(model: Option<&SemanticModel>, r: &Report) -> Option<Self> {
        Self::made(model, r, &|_| true)
    }

    fn made(
        model: Option<&SemanticModel>,
        r: &Report,
        named: &dyn Fn(&ReportMeasure) -> bool,
    ) -> Option<Self> {
        let mut measures = report_measures(r);
        measures.retain(named);
        if let Some(m) = model {
            measures.retain(|x| !hidden(m, x));
        }
        if measures.is_empty() {
            return None;
        }
        let model = match model {
            Some(m) => extended_model(m, &measures),
            None => {
                let none = SemanticModel {
                    annotations: vec![Annotation {
                        name: ALONE.into(),
                        value: String::new(),
                    }],
                    ..Default::default()
                };
                extended_model(&none, &measures)
            }
        };
        Some(Self { model, measures })
    }

    /// The measures of the report that the current call's caller may name (`view.interact`), beside `model`, what they may name
    /// of the model.
    pub(crate) fn of_reader(s: &Session, model: Option<&SemanticModel>, r: &Report) -> Option<Self> {
        Self::made(model, r, &|x| {
            !s.model.as_ref().is_some_and(|m| hidden(m, x)) && !s.served_hides(x)
        })
    }

    pub(crate) fn of_session(s: &Session) -> Option<Self> {
        Self::of(s.model.as_ref(), s.report.as_ref()?)
    }

    /// The model fields are resolved against ([`crate::refs::resolve_field`]): a measure of the report is one of its table.
    pub(crate) fn model(&self) -> &SemanticModel {
        &self.model
    }

    /// `f` with its source, when it is a measure of the report.
    pub(crate) fn field(&self, f: FieldRef) -> FieldRef {
        match &f {
            FieldRef::Measure { table, measure } => self.find(table, measure).map_or(f, binding),
            _ => f,
        }
    }

    fn find(&self, table: &str, name: &str) -> Option<&ReportMeasure> {
        let mut all = self.measures.iter();
        all.find(|m| m.name.same_name(name) && m.entity.eq_ignore_ascii_case(table))
    }

    /// The measures of the report in `fields` as the model's.
    pub(crate) fn lend<'f>(&self, fields: impl Iterator<Item = &'f mut FieldRef>) {
        for f in fields {
            if let FieldRef::Other { raw } = &*f
                && let Some((table, name)) = crate::preview::own::measure_of(raw)
                && self.find(table, name).is_some()
            {
                *f = FieldRef::Measure {
                    table: table.to_string(),
                    measure: name.to_string(),
                };
            }
        }
    }

    /// Gives the measures of the report in `v` their source.
    fn mark_visual(&self, v: &mut Visual) {
        for b in &mut v.fields {
            match &mut b.field {
                FieldRef::Other { raw } => self.mark(raw),
                f => *f = self.field(f.clone()),
            }
        }
        v.visual_extra.values_mut().for_each(|x| self.mark(x));
        if let Some(f) = &mut v.filter_config {
            self.mark(f);
        }
    }

    /// Gives the measures of the report that `v` names their source.
    pub(crate) fn mark(&self, v: &mut Value) {
        self.mark_at(v, 0);
    }

    fn mark_at(&self, v: &mut Value, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        let d = depth.saturating_add(1);
        match v {
            Value::Object(o) => {
                if let Some(Value::Object(m)) = o.get_mut("Measure") {
                    self.mark_direct(m);
                }
                if o.get("From").is_some_and(Value::is_array) {
                    self.mark_sources(o);
                }
                o.values_mut().for_each(|x| self.mark_at(x, d));
            }
            Value::Array(l) => l.iter_mut().for_each(|x| self.mark_at(x, d)),
            _ => {}
        }
    }

    /// `m`, the `Measure` of an expression that names its table.
    fn mark_direct(&self, m: &mut Map<String, Value>) {
        let name = m.get("Property").and_then(Value::as_str);
        let source = m.get("Expression").and_then(|e| e.get("SourceRef"));
        let table = source.and_then(|s| s.get("Entity")).and_then(Value::as_str);
        let (Some(name), Some(table)) = (name, table) else {
            return;
        };
        let Some(of) = self.find(table, name) else { return };
        let marked = json!({"Schema": of.schema, "Entity": table});
        if let Some(s) = m.get_mut("Expression").and_then(|e| e.get_mut("SourceRef"))
            && s.get("Schema").is_none()
        {
            *s = marked;
        }
    }

    /// `q`, a query or a filter with its `From`: an alias that only measures of the report use is the report's; one that other
    /// fields of the table use too is kept, and the measures get another.
    fn mark_sources(&self, q: &mut Map<String, Value>) {
        let Some(Value::Array(mut from)) = q.get("From").cloned() else {
            return;
        };
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let mut taken: Vec<String> = from.iter().filter_map(|f| text(f, "Name")).collect();
        for i in 0..from.len() {
            let Some(f) = from.get(i) else { break };
            let (Some(alias), Some(table), None) = (text(f, "Name"), text(f, "Entity"), f.get("Schema"))
            else {
                continue;
            };
            let mut used = Used::default();
            for (k, x) in q.iter_mut() {
                if k != "From" {
                    self.each_use(x, &alias, &table, None, &mut used, 0);
                }
            }
            let Some(schema) = used.schema else { continue };
            if !used.by_others {
                if let Some(slot) = from.get_mut(i) {
                    *slot = source(&alias, &schema, &table);
                }
                continue;
            }
            let other = alias_for(&table, &taken);
            taken.push(other.clone());
            for (k, x) in q.iter_mut() {
                if k != "From" {
                    self.each_use(x, &alias, &table, Some(&other), &mut Used::default(), 0);
                }
            }
            from.push(source(&other, &schema, &table));
        }
        q.insert("From".into(), Value::Array(from));
    }

    /// Notes what reads `alias`, a source of `table`, in `v`, and has the measures of the report read `to` in its place. A query
    /// inside has sources of its own.
    fn each_use(
        &self,
        v: &mut Value,
        alias: &str,
        table: &str,
        to: Option<&str>,
        used: &mut Used,
        depth: usize,
    ) {
        if depth > MAX_DEPTH {
            return;
        }
        let d = depth.saturating_add(1);
        match v {
            Value::Array(l) => l
                .iter_mut()
                .for_each(|x| self.each_use(x, alias, table, to, used, d)),
            Value::Object(o) if !o.contains_key("From") => {
                for (k, x) in o.iter_mut() {
                    let name = x.get("Property").and_then(Value::as_str);
                    let of = name.filter(|_| k == "Measure").and_then(|n| self.find(table, n));
                    if let Some(of) = of
                        && let Some(s) = x.pointer_mut("/Expression/SourceRef/Source")
                        && s.as_str() == Some(alias)
                    {
                        used.schema = Some(of.schema.clone());
                        if let Some(to) = to {
                            *s = json!(to);
                        }
                    } else if k == "Source" && x.as_str() == Some(alias) {
                        used.by_others = true;
                    } else {
                        self.each_use(x, alias, table, to, used, d);
                    }
                }
            }
            _ => {}
        }
    }
}

/// What reads a source of a query.
#[derive(Default)]
struct Used {
    /// The name of the report's extension, when one of its measures does.
    schema: Option<String>,
    by_others: bool,
}

fn source(alias: &str, schema: &str, table: &str) -> Value {
    json!({"Name": alias, "Schema": schema, "Entity": table, "Type": 0})
}

/// Runs `edit` on `v` with the measures of its report (`own`) among the model's, and writes them with their source. Nothing of
/// `v` changes when it fails.
pub(crate) fn edited<T>(
    own: Option<&Own>,
    model: Option<&SemanticModel>,
    v: &mut Visual,
    edit: impl FnOnce(&mut Visual, Option<&SemanticModel>) -> Result<T, String>,
) -> Result<T, String> {
    let Some(own) = own else {
        return edit(v, model);
    };
    let mut lent = v.clone();
    own.lend(lent.fields.iter_mut().map(|b| &mut b.field));
    let before = lent.clone();
    let out = edit(&mut lent, Some(&own.model))?;
    if lent != before {
        own.mark_visual(&mut lent);
        *v = lent;
    }
    Ok(out)
}
