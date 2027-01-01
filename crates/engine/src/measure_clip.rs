//! Measures that come along with a visual taken into another report (docs/inspiration.md "Take a
//! visual"): what `visual.copy` keeps of their definitions (`clip.definitions`), and their making in
//! the model the visual is pasted in (`bring` at `visual.paste` and `visual.replace_fields`).
//!
//! A definition comes with the measures it is made of, and the columns and tables its formulas name.
//! Those the other model does not have are chosen there (`fields`, as for the visual's own), and
//! the formulas are written with them. A measure the model has under the same name is used as it is.
//!
//! Role: convert measure

use std::collections::BTreeSet;

use bicraft_dax::deps::ObjectRef;
use bicraft_dax::rename::{Renamer, Rewrite, Site};
use bicraft_model::{Column, Measure, SemanticModel, Table};
use bicraft_report::{FieldRef, Visual};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Session;
use crate::field_swap::{Used, type_name, used};

/// Most measures a clip defines, and the columns and tables they name.
const MAX_MEASURES: usize = 200;
const MAX_NAMED: usize = 2000;
/// Longest formula of one, in bytes.
const MAX_FORMULA: usize = 256 << 10;

/// One measure as the clip writes it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Definition {
    table: String,
    name: String,
    expression: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    format_string: Option<String>,
    /// The formula of a format that changes with the value.
    #[serde(skip_serializing_if = "Option::is_none")]
    format_expression: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    display_folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    hidden: bool,
}

/// A column the definitions name.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Named {
    table: String,
    column: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
}

/// `clip.definitions`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Definitions {
    measures: Vec<Definition>,
    columns: Vec<Named>,
    /// The tables named alone (`COUNTROWS(Sales)`).
    tables: Vec<String>,
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

const FORMAT: &str = "formatStringDefinition";

fn format_expression(m: &Measure) -> Option<String> {
    let text = m.extra.get(FORMAT)?.get("expression")?;
    match text {
        Value::String(s) => Some(s.clone()),
        Value::Array(lines) => {
            let lines: Vec<&str> = lines.iter().filter_map(Value::as_str).collect();
            Some(lines.join("\n"))
        }
        _ => None,
    }
}

/// The definitions of the measures `visuals` show, with those they are made of; `None` without any.
pub(crate) fn describe(m: &SemanticModel, visuals: &[Visual]) -> Option<Value> {
    let mut wanted: Vec<String> = used(visuals)
        .into_iter()
        .filter(|u| u.measure)
        .map(|u| u.name)
        .collect();
    if wanted.is_empty() {
        return None;
    }
    let renamer = Renamer::new(m);
    let mut out = Definitions::default();
    let mut at = 0usize;
    while let Some(name) = wanted.get(at).cloned() {
        at = at.saturating_add(1);
        if out.measures.len() >= MAX_MEASURES {
            break;
        }
        let Some((t, x)) = m.measure(&name) else { continue };
        if out.measures.iter().any(|d| same(&d.name, &x.name)) || x.expression.len() > MAX_FORMULA {
            continue;
        }
        let d = Definition {
            table: t.name.clone(),
            name: x.name.clone(),
            expression: x.expression.clone(),
            format_string: x.format_string.clone(),
            format_expression: format_expression(x).filter(|f| f.len() <= MAX_FORMULA),
            display_folder: x.display_folder.clone(),
            description: x.description.clone(),
            hidden: x.is_hidden,
        };
        let site = Site {
            home: Some(&t.name),
            ..Site::default()
        };
        for text in [Some(&d.expression), d.format_expression.as_ref()]
            .into_iter()
            .flatten()
        {
            for o in renamer.references_as_used(text, site).unwrap_or_default() {
                match o {
                    ObjectRef::Measure { name, .. } => {
                        if !wanted.iter().any(|w| same(w, &name)) {
                            wanted.push(name);
                        }
                    }
                    ObjectRef::Column { table, name } => {
                        let there = |c: &Named| same(&c.table, &table) && same(&c.column, &name);
                        if out.columns.len() < MAX_NAMED && !out.columns.iter().any(there) {
                            out.columns.push(Named {
                                kind: type_name(m, &table, &name).map(str::to_string),
                                table,
                                column: name,
                            });
                        }
                    }
                    ObjectRef::Table { name }
                        if out.tables.len() < MAX_NAMED && !out.tables.iter().any(|t| same(t, &name)) =>
                    {
                        out.tables.push(name);
                    }
                    _ => {}
                }
            }
        }
        out.measures.push(d);
    }
    (!out.measures.is_empty()).then(|| serde_json::to_value(out).ok())?
}

impl Definitions {
    /// As a clip (or a caller) gives them: bounded, every name and formula there.
    pub(crate) fn parse(v: Option<&Value>) -> Result<Definitions, String> {
        let Some(v) = v.filter(|v| !v.is_null()) else {
            return Ok(Definitions::default());
        };
        let d: Definitions = Definitions::deserialize(v)
            .map_err(|e| format!("`definitions` is not what visual.copy writes: {e}"))?;
        if d.measures.len() > MAX_MEASURES || d.columns.len() > MAX_NAMED || d.tables.len() > MAX_NAMED {
            return Err(format!(
                "`definitions` holds more than {MAX_MEASURES} measures or {MAX_NAMED} names"
            ));
        }
        for (i, x) in d.measures.iter().enumerate() {
            let formula = |f: &str| !f.trim().is_empty() && f.len() <= MAX_FORMULA;
            if x.name.is_empty()
                || !formula(&x.expression)
                || !x.format_expression.as_deref().is_none_or(formula)
            {
                return Err(format!(
                    "`definitions.measures[{i}]` has no name or no formula, or too long a one"
                ));
            }
        }
        Ok(d)
    }

    fn find(&self, name: &str) -> Option<&Definition> {
        self.measures.iter().find(|d| same(&d.name, name))
    }

    /// Whether the measure of this name is defined.
    pub(crate) fn defines(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    /// The columns the formulas name, as fields that can be chosen.
    pub(crate) fn columns(&self) -> Vec<Used> {
        self.columns
            .iter()
            .map(|c| Used {
                measure: false,
                table: c.table.clone(),
                name: c.column.clone(),
                hierarchy: None,
                calculation: false,
                roles: Vec::new(),
                groups: true,
            })
            .collect()
    }

    /// The model the formulas were written in, as far as they name it: what their names are read with.
    fn shadow(&self) -> SemanticModel {
        let mut m = SemanticModel::default();
        fn at<'m>(m: &'m mut SemanticModel, name: &str) -> Option<&'m mut Table> {
            if m.table(name).is_none() {
                m.tables.push(Table {
                    name: name.to_string(),
                    ..Table::default()
                });
            }
            m.table_mut(name)
        }
        for c in &self.columns {
            if let Some(t) = at(&mut m, &c.table) {
                t.columns.push(Column {
                    name: c.column.clone(),
                    ..Column::default()
                });
            }
        }
        for t in &self.tables {
            at(&mut m, t);
        }
        for d in &self.measures {
            if let Some(t) = at(&mut m, &d.table) {
                t.measures.push(Measure {
                    name: d.name.clone(),
                    expression: d.expression.clone(),
                    ..Measure::default()
                });
            }
        }
        m
    }
}

/// What `name` needs to be made in `m`: the measures, those it is made of first, that `m` does not
/// have.
fn order<'d>(
    d: &'d Definitions,
    m: &SemanticModel,
    renamer: &Renamer<'_>,
    names: &[String],
) -> Result<Vec<&'d Definition>, String> {
    let mut out: Vec<&Definition> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    // (a measure, whether those it is made of are in)
    let mut stack: Vec<(String, bool)> = names.iter().rev().map(|n| (n.clone(), false)).collect();
    while let Some((name, ready)) = stack.pop() {
        if m.measure(&name).is_some() {
            continue;
        }
        let x = d.find(&name).ok_or_else(|| {
            format!(
                "the copied visual does not hold the definition of {}",
                crate::edit::dax_measure(&name)
            )
        })?;
        if ready {
            out.push(x);
            continue;
        }
        if !seen.insert(name.to_lowercase()) {
            continue;
        }
        stack.push((name, true));
        for o in objects(renamer, x)? {
            if let ObjectRef::Measure { name, .. } = o {
                stack.push((name, false));
            }
        }
    }
    Ok(out)
}

fn objects(renamer: &Renamer<'_>, d: &Definition) -> Result<Vec<ObjectRef>, String> {
    let site = Site {
        home: Some(&d.table),
        ..Site::default()
    };
    let mut out = Vec::new();
    for text in [Some(&d.expression), d.format_expression.as_ref()]
        .into_iter()
        .flatten()
    {
        out.extend(
            renamer
                .references_as_used(text, site)
                .ok_or_else(|| unreadable(d))?,
        );
    }
    Ok(out)
}

fn unreadable(d: &Definition) -> String {
    format!(
        "the formula of {} cannot be read: it cannot come along",
        crate::edit::dax_measure(&d.name)
    )
}

/// A column chosen for one the formulas name: `(from, to)`.
pub(crate) type Chosen = (Used, Option<FieldRef>);

/// The column of `m` that stands for `table[name]`.
fn column_for(m: &SemanticModel, chosen: &[Chosen], table: &str, name: &str) -> Option<(String, String)> {
    let picked = chosen
        .iter()
        .find(|(u, _)| u.is_column() && same(&u.table, table) && same(&u.name, name));
    match picked {
        Some((_, Some(FieldRef::Column { table, column } | FieldRef::Aggregation { table, column, .. }))) => {
            Some((table.clone(), column.clone()))
        }
        Some(_) => None,
        None => {
            let t = m.table(table)?;
            Some((t.name.clone(), t.column(name)?.name.clone()))
        }
    }
}

/// The table of `m` that stands for `table` named alone: the one its chosen columns are in, when
/// they are in one, else the one of the same name.
fn table_for(d: &Definitions, m: &SemanticModel, chosen: &[Chosen], table: &str) -> Option<String> {
    let mut to: Vec<String> = Vec::new();
    for c in d.columns.iter().filter(|c| same(&c.table, table)) {
        if let Some((t, _)) = column_for(m, chosen, &c.table, &c.column)
            && !to.iter().any(|x| same(x, &t))
        {
            to.push(t);
        }
    }
    match to.as_slice() {
        [one] => Some(one.clone()),
        _ => m.table(table).map(|t| t.name.clone()),
    }
}

/// What the measures `names` need that the model lacks and no choice gives: the columns (to be
/// chosen in `fields`), then the tables.
pub(crate) fn lacking(
    d: &Definitions,
    m: &SemanticModel,
    names: &[String],
    chosen: &[Chosen],
) -> Result<(Vec<Used>, Vec<String>), String> {
    let shadow = d.shadow();
    let renamer = Renamer::new(&shadow);
    let (mut columns, mut tables): (Vec<Used>, Vec<String>) = (Vec::new(), Vec::new());
    for x in order(d, m, &renamer, names)? {
        for o in objects(&renamer, x)? {
            match o {
                ObjectRef::Column { table, name } if column_for(m, chosen, &table, &name).is_none() => {
                    let new = d
                        .columns()
                        .into_iter()
                        .find(|u| same(&u.table, &table) && same(&u.name, &name));
                    if let Some(u) = new.filter(|u| !columns.contains(u)) {
                        columns.push(u);
                    }
                }
                ObjectRef::Table { name }
                    if table_for(d, m, chosen, &name).is_none()
                        // (a column chosen in it will say which)
                        && !tables.iter().any(|t| same(t, &name)) =>
                {
                    tables.push(name);
                }
                _ => {}
            }
        }
    }
    Ok((columns, tables))
}

/// The type a column the formulas name had.
pub(crate) fn type_of(d: &Definitions, u: &Used) -> Option<String> {
    d.columns
        .iter()
        .find(|c| same(&c.table, &u.table) && same(&c.column, &u.name))?
        .kind
        .clone()
        .filter(|t| ["date", "text", "boolean", "number"].contains(&t.as_str()))
}

/// Makes the measures `names` (and those they are made of) in the session's model, their formulas
/// written with its fields: `[{measure, table, expression}]`. On an error nothing is made.
pub(crate) fn bring(
    s: &mut Session,
    d: &Definitions,
    names: &[String],
    chosen: &[Chosen],
    home: Option<&str>,
) -> Result<Vec<Value>, String> {
    let m = s
        .model
        .as_ref()
        .ok_or("no model is open: there is none to bring the measures into")?;
    let home = match home {
        Some(h) => Some(
            m.table(h)
                .map(|t| t.name.clone())
                .ok_or_else(|| crate::not_found::table(m, h))?,
        ),
        None => None,
    };
    let (columns, tables) = lacking(d, m, names, chosen)?;
    if !columns.is_empty() || !tables.is_empty() {
        let list: Vec<String> = columns
            .iter()
            .map(Used::text)
            .chain(tables.iter().map(|t| crate::edit::dax_table(t)))
            .collect();
        return Err(format!(
            "the measures to bring name {}, which this model does not have: choose the columns in `fields`",
            list.join(", ")
        ));
    }
    let shadow = d.shadow();
    let renamer = Renamer::new(&shadow);
    let mut ready: Vec<(Value, Option<String>)> = Vec::new();
    for x in order(d, m, &renamer, names)? {
        let site = Site {
            home: Some(&x.table),
            ..Site::default()
        };
        let first = std::cell::RefCell::new(None::<String>);
        let to = |o: &ObjectRef| match o {
            ObjectRef::Column { table, name } => {
                let (table, name) = column_for(m, chosen, table, name)?;
                first.borrow_mut().get_or_insert_with(|| table.clone());
                Some(ObjectRef::Column { table, name })
            }
            ObjectRef::Table { name } => Some(ObjectRef::Table {
                name: table_for(d, m, chosen, name)?,
            }),
            ObjectRef::Measure { table, name } => Some(ObjectRef::Measure {
                table: table.clone(),
                name: name.clone(),
            }),
            _ => None,
        };
        let write = |text: &str| match renamer.replace(text, site, &to) {
            Rewrite::Unchanged => Ok(text.to_string()),
            Rewrite::Rewritten { text, .. } => Ok(text),
            Rewrite::Unparsable => Err(unreadable(x)),
        };
        let expression = write(&x.expression)?;
        let format = x.format_expression.as_deref().map(write).transpose()?;
        let table = home
            .clone()
            .or_else(|| m.table(&x.table).map(|t| t.name.clone()))
            .or_else(|| first.borrow().clone())
            .or_else(|| {
                let shown = m.tables.iter().find(|t| !t.is_hidden);
                shown.or(m.tables.first()).map(|t| t.name.clone())
            })
            .ok_or("the model has no table to put the measures in")?;
        ready.push((
            json!({
                "table": table, "name": x.name, "expression": expression, "format_string": x.format_string,
                "display_folder": x.display_folder, "description": x.description, "hidden": x.hidden,
            }),
            format,
        ));
    }
    let before = (s.model.clone(), s.dirty);
    let mut out = Vec::with_capacity(ready.len());
    for (p, format) in ready {
        let name = p.get("name").and_then(Value::as_str).unwrap_or_default();
        let made = crate::edit::measure_add(s, &p).and_then(|_| match &format {
            Some(f) => set_format(s, name, f),
            None => Ok(()),
        });
        if let Err(e) = made {
            (s.model, s.dirty) = before;
            return Err(format!(
                "{} cannot come along: {e}",
                crate::edit::dax_measure(name)
            ));
        }
        out.push(json!({"measure": name, "table": p["table"], "expression": p["expression"]}));
    }
    Ok(out)
}

/// Gives the measure `name` the format formula `text`, in place of its fixed format.
fn set_format(s: &mut Session, name: &str, text: &str) -> Result<(), String> {
    let m = s.model.as_mut().ok_or("no model is open")?;
    let table = m.measure(name).map(|(t, _)| t.name.clone()).unwrap_or_default();
    let context = bicraft_dax::Context {
        model: Some(m),
        table: Some(&table),
    };
    let v = bicraft_dax::validate(text, &context);
    if !v.valid {
        let why = v.diagnostics.first().map(|d| d.message.clone());
        return Err(format!("its format: {}", why.unwrap_or_default()));
    }
    if let Some(x) = m.table_mut(&table).and_then(|t| t.measure_mut(name)) {
        x.format_string = None;
        x.extra.insert(FORMAT.into(), json!({"expression": text}));
    }
    Ok(())
}
