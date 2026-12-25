//! `tmdl.script` and `tmdl.apply`: Power BI Desktop's TMDL view (Microsoft Learn, "TMDL view"
//! and "TMDL scripts"). `tmdl.script` writes model objects as a `createOrReplace` script;
//! `tmdl.apply` runs one against the open model: each object the script declares replaces the
//! model's object of that type and name, with all its descendants, or is added, and the members
//! under `ref table T` replace or add members of T. The whole script is one edit (one undo step):
//! a script that does not parse, names an unknown `ref` table, or brings DAX that does not
//! validate changes nothing, and the error gives `line L, column C` positions in the script.
//! `docs/formats/tmdl-view.md` has the details.

use bicraft_model::{SemanticModel, Table};
use bicraft_tmdl::{ScriptEntry, Scripted};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::commands::model;
use crate::edit::{self, Edit};
use crate::params::{allow, force, opt_bool, str_param};

/// Largest script accepted.
const MAX_SCRIPT_BYTES: usize = 64 * 1024 * 1024;
/// Most objects one `tmdl.script` call scripts.
const MAX_OBJECTS: usize = 100_000;
/// Most diagnostics listed in an error.
const MAX_LISTED: usize = 20;

fn text(v: &Value, key: &str) -> Result<String, String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("each object needs `{key}` (a string)"))
}

/// The `objects` param of `tmdl.script`.
fn scripted(p: &Value) -> Result<Vec<Scripted>, String> {
    let list = match p.get("objects") {
        None | Some(Value::Null) => return Ok(vec![Scripted::Model]),
        Some(Value::Array(a)) => a,
        Some(_) => return Err("`objects` must be a list of {kind, name, table?}".into()),
    };
    if list.is_empty() {
        return Err(
            "`objects` is empty: name the objects to script, or leave it out for the whole model".into(),
        );
    }
    if list.len() > MAX_OBJECTS {
        return Err(format!("at most {MAX_OBJECTS} objects at once"));
    }
    let mut out = Vec::new();
    for o in list {
        if !o.is_object() {
            return Err("each object is {kind, name, table?}".into());
        }
        let kind = text(o, "kind")?.to_ascii_lowercase();
        let name = || text(o, "name");
        let member = |f: fn(String, String) -> Scripted| -> Result<Scripted, String> {
            Ok(f(text(o, "table")?, name()?))
        };
        out.push(match kind.as_str() {
            "model" => Scripted::Model,
            "table" | "calculation_group" | "calculated_table" => Scripted::Table(name()?),
            "column" => member(|table, name| Scripted::Column { table, name })?,
            "measure" => member(|table, name| Scripted::Measure { table, name })?,
            "hierarchy" => member(|table, name| Scripted::Hierarchy { table, name })?,
            "partition" => member(|table, name| Scripted::Partition { table, name })?,
            "function" => Scripted::Function(name()?),
            "expression" => Scripted::Expression(name()?),
            "relationship" => Scripted::Relationship(name()?),
            "role" => Scripted::Role(name()?),
            "perspective" => Scripted::Perspective(name()?),
            "culture" => Scripted::Culture(name()?),
            other => {
                return Err(format!(
                    "unknown object kind `{other}` (model, table, column, measure, hierarchy, partition, \
                     function, expression, relationship, role, perspective, culture)"
                ));
            }
        });
    }
    Ok(out)
}

/// `tmdl.script {objects?}`.
pub(crate) fn tmdl_script(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["objects"])?;
    let objects = scripted(p)?;
    let m = model(s)?;
    let script = bicraft_tmdl::script(m, &objects)?;
    Ok(json!({"script": script, "count": objects.len()}))
}

// ---------------------------------------------------------------------------------------------
// tmdl.apply
// ---------------------------------------------------------------------------------------------

/// Column (1-based, in characters) of a line's first non-blank character.
fn first_column(lines: &[&str], line: usize) -> usize {
    lines.get(line.saturating_sub(1)).map_or(1, |l| {
        l.chars()
            .take_while(|c| c.is_whitespace())
            .count()
            .saturating_add(1)
    })
}

/// A DAX expression of the script, to validate, with where it starts in the script.
struct DaxCheck {
    object: String,
    expression: String,
    table: Option<String>,
    function: Option<String>,
    /// The line of the object's declaration.
    line: usize,
}

/// 1-based line and column (in characters) of byte `at` of `text`, counted as a DAX diagnostic
/// counts its start.
pub(crate) fn line_col(text: &str, at: usize) -> (usize, usize) {
    let before = text.get(..at.min(text.len())).unwrap_or_default();
    let line = before.matches('\n').count().saturating_add(1);
    let start = before.rfind('\n').map_or(0, |i| i.saturating_add(1));
    let column = before.get(start..).map_or(0, |s| s.chars().count());
    (line, column.saturating_add(1))
}

/// Where a DAX diagnostic (`dline`, `dcol` in the expression) is in the script: the expression's
/// first line is searched from the declaration's line down.
fn locate(lines: &[&str], c: &DaxCheck, dline: usize, dcol: usize) -> (usize, usize) {
    let first = c.expression.lines().next().unwrap_or_default().trim();
    let start = c.line.saturating_sub(1);
    let found = (!first.is_empty())
        .then(|| {
            lines
                .iter()
                .enumerate()
                .skip(start)
                .take(10_000)
                .find_map(|(i, l)| l.find(first).map(|b| (i, b)))
        })
        .flatten();
    let Some((i, byte)) = found else {
        return (c.line, first_column(lines, c.line));
    };
    if dline <= 1 {
        let col = lines
            .get(i)
            .and_then(|l| l.get(..byte))
            .map_or(0, |b| b.chars().count());
        return (i.saturating_add(1), col.saturating_add(dcol));
    }
    let l = i.saturating_add(dline);
    // multi-line TMDL expressions are indented below their declaration; the text read has that
    // indentation removed
    let indent = first_column(lines, l).saturating_sub(1);
    (l, indent.saturating_add(dcol))
}

fn name_eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The name of a model object; a query group's is its folder.
fn json_name(v: &Value) -> &str {
    let name = v.get("name").or_else(|| v.get("folder"));
    name.and_then(Value::as_str).unwrap_or_default()
}

/// Replaces (by name) or appends `item` in the model collection `key`. Whether it replaced.
fn put_item(m: &mut SemanticModel, key: &str, item: Value) -> bool {
    let name = json_name(&item).to_string();
    match m.extra.get_mut(key) {
        Some(Value::Array(a)) => {
            if let Some(slot) = a.iter_mut().find(|v| name_eq(json_name(v), &name)) {
                *slot = item;
                true
            } else {
                a.push(item);
                false
            }
        }
        _ => {
            m.extra.insert(key.into(), Value::Array(vec![item]));
            false
        }
    }
}

fn replace_by_name<T: Clone>(list: &mut Vec<T>, item: &T, name: impl Fn(&T) -> &str) -> bool {
    let n = name(item).to_string();
    if let Some(slot) = list.iter_mut().find(|x| name_eq(name(x), &n)) {
        *slot = item.clone();
        true
    } else {
        list.push(item.clone());
        false
    }
}

/// The DAX of a table to validate: measures, calculated columns, a calculated table's partition.
fn table_checks(t: &Table, line: usize, out: &mut Vec<DaxCheck>, only: Option<(&str, &str)>) {
    let wanted = |kind: &str, name: &str| only.is_none_or(|(k, n)| k == kind && name_eq(n, name));
    for x in &t.measures {
        if wanted("measure", &x.name) {
            out.push(DaxCheck {
                object: format!("measure {}", edit::dax_measure(&x.name)),
                expression: x.expression.clone(),
                table: Some(t.name.clone()),
                function: None,
                line,
            });
        }
    }
    for c in &t.columns {
        if let Some(e) = &c.expression
            && wanted("column", &c.name)
        {
            out.push(DaxCheck {
                object: format!("calculated column {}", edit::dax_column(&t.name, &c.name)),
                expression: e.clone(),
                table: Some(t.name.clone()),
                function: None,
                line,
            });
        }
    }
    for p in &t.partitions {
        if p.source_type.eq_ignore_ascii_case("calculated")
            && let Some(e) = &p.expression
            && wanted("partition", &p.name)
        {
            out.push(DaxCheck {
                object: format!("calculated table `{}`", t.name),
                expression: e.clone(),
                table: None,
                function: None,
                line,
            });
        }
    }
}

/// The model collection a model-level TMDL object type goes into.
fn collection(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "function" => "functions",
        "perspective" => "perspectives",
        "cultureinfo" => "cultures",
        "datasource" => "dataSources",
        "querygroup" => "queryGroups",
        _ => return None,
    })
}

struct Merged {
    applied: Vec<Value>,
    checks: Vec<DaxCheck>,
    notes: Vec<String>,
}

/// Merges the script's objects into `next`.
fn merge(next: &mut SemanticModel, script: &bicraft_tmdl::Script, lines: &[&str]) -> Result<Merged, String> {
    let at = |line: usize| format!("line {line}, column {}", first_column(lines, line));
    let sm = &script.model;
    let mut out = Merged {
        applied: Vec::new(),
        checks: Vec::new(),
        notes: Vec::new(),
    };
    let action = |replaced: bool| if replaced { "replaced" } else { "added" };
    for e in &script.entries {
        let name = e.name.clone().unwrap_or_default();
        match (e.kind.as_str(), e.is_ref) {
            ("database" | "model", false) => {
                let mut whole = sm.clone();
                if e.kind == "model" {
                    whole.name.clone_from(&next.name);
                    whole.database_extra = next.database_extra.clone();
                    if whole.compatibility_level.is_none() {
                        whole.compatibility_level = next.compatibility_level;
                    }
                }
                *next = whole;
                for t in &next.tables {
                    table_checks(t, e.line, &mut out.checks, None);
                }
                out.applied
                    .push(json!({"kind": e.kind, "name": name, "action": "replaced"}));
            }
            ("table", false) => {
                let t = sm
                    .tables
                    .iter()
                    .find(|t| name_eq(&t.name, &name))
                    .ok_or_else(|| format!("{}: internal: table `{name}` was not read", at(e.line)))?;
                let replaced = replace_by_name(&mut next.tables, t, |t| &t.name);
                table_checks(t, e.line, &mut out.checks, None);
                out.applied
                    .push(json!({"kind": "table", "name": t.name, "action": action(replaced)}));
            }
            ("table", true) if !e.members.is_empty() => merge_members(next, sm, e, lines, &mut out)?,
            (_, true) => {}
            ("relationship", false) => {
                let r = sm
                    .relationships
                    .iter()
                    .find(|r| name_eq(&r.name, &name))
                    .ok_or_else(|| format!("{}: internal: relationship `{name}` was not read", at(e.line)))?;
                let replaced = replace_by_name(&mut next.relationships, r, |r| &r.name);
                out.applied
                    .push(json!({"kind": "relationship", "name": name, "action": action(replaced)}));
            }
            ("expression", false) => {
                let x = sm
                    .expressions
                    .iter()
                    .find(|x| name_eq(&x.name, &name))
                    .ok_or_else(|| format!("{}: internal: expression `{name}` was not read", at(e.line)))?;
                let replaced = replace_by_name(&mut next.expressions, x, |x| &x.name);
                out.applied
                    .push(json!({"kind": "expression", "name": name, "action": action(replaced)}));
            }
            ("role", false) => {
                let r = sm
                    .roles
                    .iter()
                    .find(|r| name_eq(&r.name, &name))
                    .ok_or_else(|| format!("{}: internal: role `{name}` was not read", at(e.line)))?;
                for tp in &r.table_permissions {
                    if let Some(f) = &tp.filter_expression {
                        out.checks.push(DaxCheck {
                            object: format!("row filter of role `{}` on `{}`", r.name, tp.table),
                            expression: f.clone(),
                            table: Some(tp.table.clone()),
                            function: None,
                            line: e.line,
                        });
                    }
                }
                let replaced = replace_by_name(&mut next.roles, r, |r| &r.name);
                out.applied
                    .push(json!({"kind": "role", "name": name, "action": action(replaced)}));
            }
            ("annotation", false) => {
                let a = sm
                    .annotations
                    .iter()
                    .find(|a| name_eq(&a.name, &name))
                    .ok_or_else(|| format!("{}: internal: annotation `{name}` was not read", at(e.line)))?;
                let replaced = replace_by_name(&mut next.annotations, a, |a| &a.name);
                out.applied
                    .push(json!({"kind": "annotation", "name": name, "action": action(replaced)}));
            }
            (kind, false) => {
                let Some(key) = collection(kind) else {
                    return Err(format!(
                        "{}: `{kind}` objects cannot be applied at the top of a script (tables, columns, \
                         measures, hierarchies and partitions under `ref table`, functions, shared \
                         expressions, relationships, roles, perspectives, cultures, data sources, query \
                         groups, annotations, the model or the database)",
                        at(e.line)
                    ));
                };
                let item = sm
                    .extra
                    .get(key)
                    .and_then(Value::as_array)
                    .and_then(|a| a.iter().find(|v| name_eq(json_name(v), &name)))
                    .cloned()
                    .ok_or_else(|| format!("{}: internal: {kind} `{name}` was not read", at(e.line)))?;
                if kind == "function" {
                    if let Err(m) = crate::udf::check_function_name(&name) {
                        return Err(format!("{}: {m}", at(e.line)));
                    }
                    if let Some(x) = item.get("expression").and_then(bicraft_dax::udf::expression_text) {
                        out.checks.push(DaxCheck {
                            object: format!("function `{name}`"),
                            expression: x,
                            table: None,
                            function: Some(name.clone()),
                            line: e.line,
                        });
                    }
                }
                let replaced = put_item(next, key, item);
                out.applied
                    .push(json!({"kind": kind, "name": name, "action": action(replaced)}));
            }
        }
    }
    Ok(out)
}

/// A compatibility level a script needs and the model does not have.
struct Upgrade {
    from: u32,
    to: u32,
    needs: Vec<bicraft_tmdl::levels::Needs>,
}

impl Upgrade {
    /// What the script `text` needs above the level of `next`, the model with the script merged.
    fn of(text: &str, next: &SemanticModel) -> Option<Upgrade> {
        let from = next.compatibility_level?;
        let needs = bicraft_tmdl::levels::above(text, from);
        let to = needs.iter().map(|n| n.level).max()?;
        Some(Upgrade { from, to, needs })
    }

    /// `` function `F` (1702), … ``.
    fn objects(&self) -> String {
        let shown: Vec<String> = self
            .needs
            .iter()
            .take(MAX_LISTED)
            .map(|n| format!("{} ({})", n.object, n.level))
            .collect();
        match self.needs.len().saturating_sub(MAX_LISTED) {
            0 => shown.join(", "),
            more => format!("{} and {more} more", shown.join(", ")),
        }
    }

    fn json(&self, lines: &[&str]) -> Value {
        let objects: Vec<Value> = self
            .needs
            .iter()
            .take(MAX_PREVIEWED)
            .map(|n| {
                json!({"object": n.object, "level": n.level, "line": n.line,
                       "column": first_column(lines, n.line)})
            })
            .collect();
        json!({"current": self.from, "required": self.to, "objects": objects})
    }
}

/// The references and names the script breaks ([`crate::tmdl_effects::broken`]), each at the line
/// of the object it is about.
fn broken(
    before: &SemanticModel,
    next: &SemanticModel,
    script: &bicraft_tmdl::Script,
    lines: &[&str],
) -> Vec<Problem> {
    let line_of = |names: &[String]| {
        let named = |n: Option<&String>, name: &str| n.is_some_and(|n| name_eq(n, name));
        names
            .iter()
            .find_map(|name| {
                script.entries.iter().find_map(|e| {
                    let member = e.members.iter().find(|m| named(m.name.as_ref(), name));
                    member
                        .map(|m| m.line)
                        .or_else(|| named(e.name.as_ref(), name).then_some(e.line))
                })
            })
            .or_else(|| script.entries.first().map(|e| e.line))
            .unwrap_or(1)
    };
    crate::tmdl_effects::broken(before, next)
        .into_iter()
        .map(|b| {
            let line = line_of(&b.names);
            (line, first_column(lines, line), b.message)
        })
        .collect()
}

fn merge_members(
    next: &mut SemanticModel,
    sm: &SemanticModel,
    e: &ScriptEntry,
    lines: &[&str],
    out: &mut Merged,
) -> Result<(), String> {
    let at = |line: usize| format!("line {line}, column {}", first_column(lines, line));
    let name = e.name.clone().unwrap_or_default();
    let ti = next
        .tables
        .iter()
        .position(|t| name_eq(&t.name, &name))
        .ok_or_else(|| {
            format!(
                "{}: ref table `{name}`: the model has no table `{name}`",
                at(e.line)
            )
        })?;
    let src = sm
        .tables
        .iter()
        .find(|t| name_eq(&t.name, &name))
        .ok_or_else(|| format!("{}: internal: the members of `{name}` were not read", at(e.line)))?;
    for mem in &e.members {
        if mem.is_ref {
            merge_nested(next, ti, src, mem, lines, out)?;
            continue;
        }
        let mname = mem.name.clone().unwrap_or_default();
        let replaced = match mem.kind.as_str() {
            "calculationgroup" => {
                let g = src.extra.get("calculationGroup").cloned().ok_or_else(|| {
                    format!("{}: internal: the calculation group was not read", at(mem.line))
                })?;
                calc_item_checks(&name, &g, None, mem.line, &mut out.checks);
                let t = edit::table_at(next, ti)?;
                t.extra.insert("calculationGroup".into(), g).is_some()
            }
            "measure" => {
                let x = src
                    .measures
                    .iter()
                    .find(|x| name_eq(&x.name, &mname))
                    .ok_or_else(|| format!("{}: internal: measure `{mname}` was not read", at(mem.line)))?;
                if let Some(other) = next
                    .tables
                    .iter()
                    .enumerate()
                    .find(|(i, t)| *i != ti && t.measures.iter().any(|m| name_eq(&m.name, &mname)))
                {
                    return Err(format!(
                        "{}: the model already has a measure [{mname}] in table `{}`: measure names are \
                         unique in a model",
                        at(mem.line),
                        other.1.name
                    ));
                }
                let t = edit::table_at(next, ti)?;
                let replaced = replace_by_name(&mut t.measures, x, |x| &x.name);
                table_checks(src, mem.line, &mut out.checks, Some(("measure", &mname)));
                replaced
            }
            "column" => {
                let c = src
                    .columns
                    .iter()
                    .find(|c| name_eq(&c.name, &mname))
                    .ok_or_else(|| format!("{}: internal: column `{mname}` was not read", at(mem.line)))?;
                let t = edit::table_at(next, ti)?;
                let replaced = replace_by_name(&mut t.columns, c, |c| &c.name);
                table_checks(src, mem.line, &mut out.checks, Some(("column", &mname)));
                replaced
            }
            "partition" => {
                let p = src
                    .partitions
                    .iter()
                    .find(|p| name_eq(&p.name, &mname))
                    .ok_or_else(|| format!("{}: internal: partition `{mname}` was not read", at(mem.line)))?;
                let t = edit::table_at(next, ti)?;
                let replaced = replace_by_name(&mut t.partitions, p, |p| &p.name);
                table_checks(src, mem.line, &mut out.checks, Some(("partition", &mname)));
                replaced
            }
            "hierarchy" => {
                let h = src
                    .extra
                    .get("hierarchies")
                    .and_then(Value::as_array)
                    .and_then(|a| a.iter().find(|h| name_eq(json_name(h), &mname)))
                    .cloned()
                    .ok_or_else(|| format!("{}: internal: hierarchy `{mname}` was not read", at(mem.line)))?;
                let t = edit::table_at(next, ti)?;
                match t.extra.get_mut("hierarchies") {
                    Some(Value::Array(a)) => {
                        if let Some(slot) = a.iter_mut().find(|v| name_eq(json_name(v), &mname)) {
                            *slot = h;
                            true
                        } else {
                            a.push(h);
                            false
                        }
                    }
                    _ => {
                        t.extra.insert("hierarchies".into(), Value::Array(vec![h]));
                        false
                    }
                }
            }
            other => {
                return Err(format!(
                    "{}: `{other}` cannot be replaced under `ref table`: script the whole table",
                    at(mem.line)
                ));
            }
        };
        out.applied.push(json!({
            "kind": mem.kind, "table": name, "name": mname,
            "action": if replaced { "replaced" } else { "added" },
        }));
    }
    Ok(())
}

/// The DAX of a calculation group's items (`only`: that item), to validate.
fn calc_item_checks(table: &str, group: &Value, only: Option<&str>, line: usize, out: &mut Vec<DaxCheck>) {
    for item in group
        .get("calculationItems")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let iname = json_name(item);
        if only.is_some_and(|o| !name_eq(o, iname)) {
            continue;
        }
        if let Some(x) = item.get("expression").and_then(bicraft_dax::udf::expression_text) {
            out.push(DaxCheck {
                object: format!("calculation item `{iname}` of `{table}`"),
                expression: x,
                table: Some(table.to_string()),
                function: None,
                line,
            });
        }
    }
}

/// Replaces (by name) or adds `item` in the JSON list `list`, keeping the replaced item's
/// `ordinal`, or giving a new one the next. Whether it replaced.
fn put_ordered(list: &mut Vec<Value>, mut item: Value) -> bool {
    let name = json_name(&item).to_string();
    let next_ordinal = list.len();
    match list.iter_mut().find(|v| name_eq(json_name(v), &name)) {
        Some(slot) => {
            if let (Some(o), Some(ord)) = (item.as_object_mut(), slot.get("ordinal").cloned()) {
                o.insert("ordinal".into(), ord);
            }
            *slot = item;
            true
        }
        None => {
            if let Some(o) = item.as_object_mut() {
                o.insert("ordinal".into(), json!(next_ordinal));
            }
            list.push(item);
            false
        }
    }
}

/// The nested objects under a `ref measure`, `ref column`, `ref hierarchy` or `ref
/// calculationGroup` of `ref table`: each is replaced or added alone, the member itself kept.
fn merge_nested(
    next: &mut SemanticModel,
    ti: usize,
    src: &Table,
    mem: &bicraft_tmdl::ScriptMember,
    lines: &[&str],
    out: &mut Merged,
) -> Result<(), String> {
    let at = |line: usize| format!("line {line}, column {}", first_column(lines, line));
    let mname = mem.name.clone().unwrap_or_default();
    let table = next.tables.get(ti).map(|t| t.name.clone()).unwrap_or_default();
    let missing = |what: &str| {
        format!(
            "{}: ref {what} `{mname}`: table `{table}` has no {what} `{mname}`",
            at(mem.line)
        )
    };
    let internal = |line: usize, what: &str| format!("{}: internal: {what} was not read", at(line));
    for c in &mem.children {
        let cname = c.name.clone().unwrap_or_default();
        let replaced = match (mem.kind.as_str(), c.kind.as_str()) {
            ("measure", "kpi") => {
                let kpi = src
                    .measures
                    .iter()
                    .find(|m| name_eq(&m.name, &mname))
                    .and_then(|m| m.extra.get("kpi"))
                    .cloned()
                    .ok_or_else(|| internal(c.line, "the kpi"))?;
                for key in ["targetExpression", "statusExpression", "trendExpression"] {
                    if let Some(x) = kpi.get(key).and_then(bicraft_dax::udf::expression_text) {
                        out.checks.push(DaxCheck {
                            object: format!("{key} of the KPI of measure {}", edit::dax_measure(&mname)),
                            expression: x,
                            table: Some(table.clone()),
                            function: None,
                            line: c.line,
                        });
                    }
                }
                let t = edit::table_at(next, ti)?;
                let m = t
                    .measures
                    .iter_mut()
                    .find(|m| name_eq(&m.name, &mname))
                    .ok_or_else(|| missing("measure"))?;
                m.extra.insert("kpi".into(), kpi).is_some()
            }
            ("measure" | "column", "annotation") => {
                let from = if mem.kind == "measure" {
                    src.measures
                        .iter()
                        .find(|m| name_eq(&m.name, &mname))
                        .map(|m| &m.annotations)
                } else {
                    src.columns
                        .iter()
                        .find(|m| name_eq(&m.name, &mname))
                        .map(|m| &m.annotations)
                };
                let a = from
                    .and_then(|list| list.iter().find(|a| name_eq(&a.name, &cname)))
                    .cloned()
                    .ok_or_else(|| internal(c.line, "the annotation"))?;
                let t = edit::table_at(next, ti)?;
                let list = if mem.kind == "measure" {
                    t.measures
                        .iter_mut()
                        .find(|m| name_eq(&m.name, &mname))
                        .map(|m| &mut m.annotations)
                        .ok_or_else(|| missing("measure"))?
                } else {
                    t.columns
                        .iter_mut()
                        .find(|m| name_eq(&m.name, &mname))
                        .map(|m| &mut m.annotations)
                        .ok_or_else(|| missing("column"))?
                };
                replace_by_name(list, &a, |a| &a.name)
            }
            ("hierarchy", "level") => {
                let level = src
                    .extra
                    .get("hierarchies")
                    .and_then(Value::as_array)
                    .and_then(|a| a.iter().find(|h| name_eq(json_name(h), &mname)))
                    .and_then(|h| h.get("levels"))
                    .and_then(Value::as_array)
                    .and_then(|a| a.iter().find(|l| name_eq(json_name(l), &cname)))
                    .cloned()
                    .ok_or_else(|| internal(c.line, "the level"))?;
                let t = edit::table_at(next, ti)?;
                let column = level.get("column").and_then(Value::as_str).unwrap_or_default();
                if !t.columns.iter().any(|x| name_eq(&x.name, column)) {
                    return Err(format!(
                        "{}: level `{cname}`: table `{table}` has no column `{column}`",
                        at(c.line)
                    ));
                }
                let h = t
                    .extra
                    .get_mut("hierarchies")
                    .and_then(Value::as_array_mut)
                    .and_then(|a| a.iter_mut().find(|h| name_eq(json_name(h), &mname)))
                    .and_then(Value::as_object_mut)
                    .ok_or_else(|| missing("hierarchy"))?;
                if !h.get("levels").is_some_and(Value::is_array) {
                    h.insert("levels".into(), Value::Array(Vec::new()));
                }
                let levels = h
                    .get_mut("levels")
                    .and_then(Value::as_array_mut)
                    .ok_or_else(|| internal(c.line, "the levels"))?;
                put_ordered(levels, level)
            }
            ("calculationgroup", "calculationitem") => {
                let group = src
                    .extra
                    .get("calculationGroup")
                    .ok_or_else(|| internal(c.line, "the calculation group"))?;
                let item = group
                    .get("calculationItems")
                    .and_then(Value::as_array)
                    .and_then(|a| a.iter().find(|i| name_eq(json_name(i), &cname)))
                    .cloned()
                    .ok_or_else(|| internal(c.line, "the calculation item"))?;
                calc_item_checks(&table, group, Some(&cname), c.line, &mut out.checks);
                let t = edit::table_at(next, ti)?;
                let g = t
                    .extra
                    .get_mut("calculationGroup")
                    .and_then(Value::as_object_mut)
                    .ok_or_else(|| {
                        format!(
                            "{}: ref calculationGroup: table `{table}` is not a calculation group",
                            at(mem.line)
                        )
                    })?;
                if !g.get("calculationItems").is_some_and(Value::is_array) {
                    g.insert("calculationItems".into(), Value::Array(Vec::new()));
                }
                let items = g
                    .get_mut("calculationItems")
                    .and_then(Value::as_array_mut)
                    .ok_or_else(|| internal(c.line, "the calculation items"))?;
                put_ordered(items, item)
            }
            (parent, child) => {
                return Err(format!(
                    "{}: a `{child}` under `ref {parent}` cannot be applied alone (kpi and annotations \
                     of a measure, annotations of a column, levels of a hierarchy, calculation items of \
                     a calculation group can): script the whole {parent}",
                    at(c.line)
                ));
            }
        };
        let mut entry = json!({
            "kind": c.kind, "table": table, "parent": {"kind": mem.kind, "name": mname},
            "action": if replaced { "replaced" } else { "added" },
        });
        if let Some(n) = &c.name {
            entry["name"] = json!(n);
        }
        out.applied.push(entry);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Renames: an object of the script whose lineage tag is the model's object of another name
// ---------------------------------------------------------------------------------------------

/// A rename a script makes, run as the matching rename command so DAX, relationships, report
/// bindings and report-level measures follow, as they do for a rename anywhere else.
struct Rename {
    command: &'static str,
    params: Value,
    kind: &'static str,
    table: Option<String>,
    from: String,
    to: String,
}

fn json_tag(v: &Value) -> Option<&str> {
    v.get("lineageTag")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
}

fn tag(t: Option<&String>) -> Option<&str> {
    t.map(String::as_str).filter(|t| !t.is_empty())
}

/// The renames the script makes against `m`: the tables (`tables`), else the members of the
/// tables it names, its functions and shared expressions. An object is renamed when the model
/// has none of its name, and has one of the same kind (in the same table, for a member) with the
/// same lineage tag under another name.
fn renames(m: &SemanticModel, script: &bicraft_tmdl::Script, tables: bool) -> Vec<Rename> {
    let sm = &script.model;
    let mut out: Vec<Rename> = Vec::new();
    let mut taken = std::collections::HashSet::new();
    let mut add = |r: Rename| {
        let key = (
            r.kind,
            r.table.clone().unwrap_or_default().to_lowercase(),
            r.from.to_lowercase(),
        );
        if taken.insert(key) {
            out.push(r);
        }
    };
    let functions = |model: &SemanticModel| {
        model
            .extra
            .get("functions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    for e in &script.entries {
        let name = e.name.clone().unwrap_or_default();
        match (e.kind.as_str(), e.is_ref, tables) {
            ("table", false, true) => {
                let Some(st) = sm.tables.iter().find(|t| name_eq(&t.name, &name)) else {
                    continue;
                };
                if m.tables.iter().any(|t| name_eq(&t.name, &st.name)) {
                    continue;
                }
                let Some(lt) = tag(st.lineage_tag.as_ref()) else {
                    continue;
                };
                if let Some(old) = m.tables.iter().find(|t| tag(t.lineage_tag.as_ref()) == Some(lt)) {
                    add(Rename {
                        command: "table.rename",
                        params: json!({"name": old.name, "new_name": st.name, "update_report": true}),
                        kind: "table",
                        table: None,
                        from: old.name.clone(),
                        to: st.name.clone(),
                    });
                }
            }
            ("table", _, false) => {
                let (Some(st), Some(mt)) = (
                    sm.tables.iter().find(|t| name_eq(&t.name, &name)),
                    m.tables.iter().find(|t| name_eq(&t.name, &name)),
                ) else {
                    continue;
                };
                for x in &st.measures {
                    let Some(lt) = tag(x.lineage_tag.as_ref()) else {
                        continue;
                    };
                    // measure names are unique in the model
                    if m.tables
                        .iter()
                        .any(|t| t.measures.iter().any(|y| name_eq(&y.name, &x.name)))
                    {
                        continue;
                    }
                    if let Some(old) = mt
                        .measures
                        .iter()
                        .find(|y| tag(y.lineage_tag.as_ref()) == Some(lt))
                    {
                        add(Rename {
                            command: "measure.rename",
                            params: json!({"table": mt.name, "name": old.name, "new_name": x.name,
                                           "update_report": true}),
                            kind: "measure",
                            table: Some(mt.name.clone()),
                            from: old.name.clone(),
                            to: x.name.clone(),
                        });
                    }
                }
                for x in &st.columns {
                    let Some(lt) = tag(x.lineage_tag.as_ref()) else {
                        continue;
                    };
                    if mt.columns.iter().any(|y| name_eq(&y.name, &x.name)) {
                        continue;
                    }
                    if let Some(old) = mt
                        .columns
                        .iter()
                        .find(|y| tag(y.lineage_tag.as_ref()) == Some(lt))
                    {
                        add(Rename {
                            command: "column.rename",
                            params: json!({"table": mt.name, "name": old.name, "new_name": x.name,
                                           "update_report": true}),
                            kind: "column",
                            table: Some(mt.name.clone()),
                            from: old.name.clone(),
                            to: x.name.clone(),
                        });
                    }
                }
            }
            ("function", false, false) => {
                let (script_fns, model_fns) = (functions(sm), functions(m));
                let Some(f) = script_fns.iter().find(|f| name_eq(json_name(f), &name)) else {
                    continue;
                };
                if model_fns.iter().any(|g| name_eq(json_name(g), &name)) {
                    continue;
                }
                let Some(lt) = json_tag(f) else { continue };
                if let Some(old) = model_fns.iter().find(|g| json_tag(g) == Some(lt)) {
                    add(Rename {
                        command: "function.rename",
                        params: json!({"name": json_name(old), "new_name": json_name(f)}),
                        kind: "function",
                        table: None,
                        from: json_name(old).to_string(),
                        to: json_name(f).to_string(),
                    });
                }
            }
            ("expression", false, false) => {
                let Some(x) = sm.expressions.iter().find(|x| name_eq(&x.name, &name)) else {
                    continue;
                };
                if m.expressions.iter().any(|y| name_eq(&y.name, &x.name)) {
                    continue;
                }
                let Some(lt) = tag(x.lineage_tag.as_ref()) else {
                    continue;
                };
                if let Some(old) = m
                    .expressions
                    .iter()
                    .find(|y| tag(y.lineage_tag.as_ref()) == Some(lt))
                {
                    add(Rename {
                        command: "expression.rename",
                        params: json!({"name": old.name, "new_name": x.name}),
                        kind: "expression",
                        table: None,
                        from: old.name.clone(),
                        to: x.name.clone(),
                    });
                }
            }
            _ => {}
        }
    }
    out
}

/// Runs the script's renames on `s` (tables first, then the rest against the renamed tables):
/// each through its rename command, so the model's DAX, relationships, roles and (with a report)
/// its bindings and report-level measures follow. Returns what was renamed.
fn run_renames(s: &mut Session, script: &bicraft_tmdl::Script) -> Result<Vec<Rename>, String> {
    let mut done = Vec::new();
    for tables in [true, false] {
        let list = renames(model(s)?, script, tables);
        for r in list {
            let cmd = crate::find_command(r.command)
                .ok_or_else(|| format!("internal: no command `{}`", r.command))?;
            (cmd.run)(s, &r.params).map_err(|e| {
                format!(
                    "the script renames {} `{}` to `{}` (same lineage tag), which failed: {e}",
                    r.kind, r.from, r.to
                )
            })?;
            done.push(r);
        }
    }
    Ok(done)
}

/// Marks the applied entries of renamed objects (`action: renamed`, `from`), adding an entry for
/// a renamed object the script declares inside another (a measure of a whole table).
fn mark_renamed(applied: &mut Vec<Value>, renamed: &[Rename]) {
    for r in renamed {
        let found = applied.iter_mut().find(|a| {
            a.get("kind").and_then(Value::as_str) == Some(r.kind)
                && a.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|n| name_eq(n, &r.to))
                && a.get("parent").is_none()
                && match &r.table {
                    Some(t) => a
                        .get("table")
                        .and_then(Value::as_str)
                        .is_some_and(|x| name_eq(x, t)),
                    None => true,
                }
        });
        match found {
            Some(a) => {
                a["action"] = json!("renamed");
                a["from"] = json!(r.from);
            }
            None => {
                let mut entry = json!({"kind": r.kind, "name": r.to, "action": "renamed", "from": r.from});
                if let Some(t) = &r.table {
                    entry["table"] = json!(t);
                }
                applied.push(entry);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// tmdl.apply and tmdl.check
// ---------------------------------------------------------------------------------------------

/// A problem of the script: `(line, column, message)`.
type Problem = (usize, usize, String);

/// Reads the script; a syntax error as a problem.
fn parse(text: &str, lines: &[&str]) -> Result<bicraft_tmdl::Script, Problem> {
    bicraft_tmdl::read_script(text).map_err(|e| match e {
        bicraft_tmdl::Error::Syntax { line, message, .. } => (line, first_column(lines, line), message),
        other => (1, 1, other.to_string()),
    })
}

/// A `line L, column C: message` error of [`merge`] or [`run_renames`] as a problem.
fn problem_of(e: &str) -> Problem {
    fn num(s: &str) -> Option<(usize, &str)> {
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        Some((s.get(..end)?.parse().ok()?, s.get(end..)?))
    }
    let parsed = e.strip_prefix("line ").and_then(|r| {
        let (line, r) = num(r)?;
        let (column, r) = num(r.strip_prefix(", column ")?)?;
        Some((line, column, r.strip_prefix(": ").unwrap_or(r).to_string()))
    });
    parsed.unwrap_or_else(|| (1, 1, e.to_string()))
}

/// What [`validate`] finds: the errors, the diagnostics per object, and every diagnostic as a
/// problem of the script (`{severity, line, column, message, object}`).
struct Validated {
    errors: Vec<Problem>,
    diagnostics: Vec<Value>,
    problems: Vec<Value>,
}

/// The DAX of every object the script touched, validated against `next`, located in the script.
fn validate(next: &SemanticModel, checks: &[DaxCheck], lines: &[&str]) -> Validated {
    let mut out = Validated {
        errors: Vec::new(),
        diagnostics: Vec::new(),
        problems: Vec::new(),
    };
    let mut validator = bicraft_dax::Validator::new(next);
    for c in checks {
        let v = match &c.function {
            Some(name) => bicraft_dax::udf::validate_function(name, &c.expression, Some(next)),
            None => validator.validate(&c.expression, c.table.as_deref()),
        };
        let mut located = Vec::new();
        for d in &v.diagnostics {
            let (line, column) = locate(lines, c, d.line, d.column);
            // where the diagnostic's span ends, counted as the DAX diagnostics count its start
            let (eline, ecol) = line_col(&c.expression, d.span.end);
            let (end_line, end_column) = locate(lines, c, eline, ecol);
            let error = d.severity == bicraft_dax::Severity::Error;
            if error {
                out.errors
                    .push((line, column, format!("{}: {} [{}]", c.object, d.message, d.code)));
            }
            located.push(json!({
                "severity": d.severity, "code": d.code, "message": d.message,
                "line": line, "column": column,
            }));
            out.problems.push(json!({
                "severity": if error { "error" } else { "warning" }, "line": line, "column": column,
                "end_line": end_line, "end_column": end_column,
                "message": format!("{} [{}]", d.message, d.code), "object": c.object,
            }));
        }
        if !located.is_empty() {
            out.diagnostics
                .push(json!({"object": c.object, "valid": v.valid, "diagnostics": located}));
        }
    }
    out.errors.sort();
    out
}

/// What a session looked like before a script's renames, put back when the script then fails.
struct Saved {
    model: Option<SemanticModel>,
    report: Option<bicraft_report::Report>,
    diagram: Option<String>,
    dirty: bool,
    report_dirty: bool,
}

impl Saved {
    fn of(s: &Session) -> Self {
        Saved {
            model: s.model.clone(),
            report: s.report.clone(),
            diagram: s.diagram_layout.clone(),
            dirty: s.dirty,
            report_dirty: s.report_dirty,
        }
    }

    fn restore(self, s: &mut Session) {
        s.model = self.model;
        s.report = self.report;
        s.diagram_layout = self.diagram;
        s.dirty = self.dirty;
        s.report_dirty = self.report_dirty;
    }
}

/// `tmdl.apply {script, force?, upgrade?}`.
pub(crate) fn tmdl_apply(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["script", "force", "upgrade"])?;
    let text = str_param(p, "script")?;
    if text.len() > MAX_SCRIPT_BYTES {
        return Err(format!("the script is larger than {MAX_SCRIPT_BYTES} bytes"));
    }
    let force = force(p)?;
    let upgrade = opt_bool(p, "upgrade")?.unwrap_or(true);
    let lines: Vec<&str> = text.lines().collect();
    let script = parse(text, &lines).map_err(|(l, c, m)| {
        format!("the script does not parse, nothing was applied: line {l}, column {c}: {m}")
    })?;
    // the renames run first, on the session: it is put back when anything after them fails
    let saved = {
        let m = model(s)?;
        (!renames(m, &script, true).is_empty() || !renames(m, &script, false).is_empty())
            .then(|| Saved::of(s))
    };
    let result = apply_script(s, text, &script, &lines, force, upgrade);
    if result.is_err()
        && let Some(saved) = saved
    {
        saved.restore(s);
    }
    result
}

fn apply_script(
    s: &mut Session,
    text: &str,
    script: &bicraft_tmdl::Script,
    lines: &[&str],
    force: bool,
    upgrade: bool,
) -> Result<Value, String> {
    let renamed = run_renames(s, script)?;
    let before = model(s)?;
    let mut next = before.clone();
    let mut merged = merge(&mut next, script, lines)?;
    mark_renamed(&mut merged.applied, &renamed);
    if let Some(u) = Upgrade::of(text, &next) {
        if !upgrade {
            let line = u.needs.first().map_or(1, |n| n.line);
            return Err(format!(
                "nothing was applied: line {line}, column {}: the script needs compatibility level {}, the \
                 model has {}: {}",
                first_column(lines, line),
                u.to,
                u.from,
                u.objects()
            ));
        }
        next.compatibility_level = Some(u.to);
        merged.notes.push(format!(
            "the compatibility level was raised from {} to {} for {}",
            u.from,
            u.to,
            u.objects()
        ));
    }
    let broken: Vec<String> = broken(before, &next, script, lines)
        .iter()
        .take(MAX_LISTED)
        .map(|(l, c, m)| format!("line {l}, column {c}: {m}"))
        .collect();
    if !broken.is_empty() {
        return Err(format!("nothing was applied: {}", broken.join("; ")));
    }
    let removed = crate::tmdl_effects::removed(before, &next);
    // the DAX the script brings, against the model with every change made
    let checked = validate(&next, &merged.checks, lines);
    let problems = checked.errors;
    if !problems.is_empty() && !force {
        let listed: Vec<String> = problems
            .iter()
            .take(MAX_LISTED)
            .map(|(l, c, m)| format!("line {l}, column {c}: {m}"))
            .collect();
        let more = problems.len().saturating_sub(MAX_LISTED);
        return Err(format!(
            "invalid DAX, nothing was applied: {}{} (pass \"force\": true to apply anyway)",
            listed.join("; "),
            if more > 0 {
                format!("; and {more} more")
            } else {
                String::new()
            }
        ));
    }
    let mut result = Map::new();
    result.insert("applied".into(), Value::Array(merged.applied));
    if !removed.is_empty() {
        result.insert("removed".into(), Value::Array(removed));
    }
    let notes = merged.notes;
    let forced: Vec<String> = problems
        .iter()
        .map(|(l, c, m)| format!("applied with invalid DAX (force): line {l}, column {c}: {m}"))
        .collect();
    let mut out = edit::apply(s, &json!({}), move |m| {
        *m = next;
        let mut e = Edit::new(Value::Object(result)).breaking();
        e.notes.extend(notes);
        e.notes.extend(forced);
        Ok(e)
    })?;
    if let Some(o) = out.as_object_mut() {
        o.insert("diagnostics".into(), Value::Array(checked.diagnostics));
    }
    Ok(out)
}

/// Largest object text a `tmdl.check` change carries (`before`, `after`).
const MAX_PREVIEW_BYTES: usize = 256 * 1024;
/// Most changes `tmdl.check` gives texts for.
const MAX_PREVIEWED: usize = 500;

/// The object an applied entry names, to script for the preview (its parent for a nested one);
/// `old`: as named before a rename.
fn scripted_of(a: &Value, old: bool) -> Option<Scripted> {
    let s = |k: &str| a.get(k).and_then(Value::as_str).map(str::to_string);
    let kind = s("kind")?;
    let name = if old {
        s("from")?
    } else {
        s("name").unwrap_or_default()
    };
    let table = s("table").unwrap_or_default();
    if let Some(parent) = a.get("parent") {
        let pk = parent.get("kind").and_then(Value::as_str)?;
        let pn = parent
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        return Some(match pk {
            "measure" => Scripted::Measure { table, name: pn },
            "column" => Scripted::Column { table, name: pn },
            "hierarchy" => Scripted::Hierarchy { table, name: pn },
            _ => Scripted::Table(table),
        });
    }
    Some(match kind.as_str() {
        "table" => Scripted::Table(name),
        "measure" => Scripted::Measure { table, name },
        "column" => Scripted::Column { table, name },
        "hierarchy" => Scripted::Hierarchy { table, name },
        "partition" => Scripted::Partition { table, name },
        "calculationgroup" => Scripted::Table(table),
        "function" => Scripted::Function(name),
        "expression" => Scripted::Expression(name),
        "relationship" => Scripted::Relationship(name),
        "role" => Scripted::Role(name),
        "perspective" => Scripted::Perspective(name),
        "cultureinfo" => Scripted::Culture(name),
        _ => return None,
    })
}

/// The object's text in `m`, without the script's command line (`None`: not in `m`, or longer
/// than a preview shows).
fn object_text(m: &SemanticModel, o: &Scripted) -> Option<String> {
    let text = bicraft_tmdl::script(m, std::slice::from_ref(o)).ok()?;
    let body = text
        .strip_prefix(bicraft_tmdl::CREATE_OR_REPLACE)
        .unwrap_or(&text)
        .trim_start_matches('\n');
    let mut out = String::with_capacity(body.len());
    for l in body.lines() {
        out.push_str(l.strip_prefix('\t').unwrap_or(l));
        out.push('\n');
    }
    (out.len() <= MAX_PREVIEW_BYTES).then_some(out)
}

/// `tmdl.check {script}`: the TMDL view's Problems and Preview. The script is read, its renames
/// run and its objects merged into a copy of the model, and their DAX validated, as `tmdl.apply`
/// does; nothing in the session changes.
pub(crate) fn tmdl_check(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["script"])?;
    let text = str_param(p, "script")?;
    if text.len() > MAX_SCRIPT_BYTES {
        return Err(format!("the script is larger than {MAX_SCRIPT_BYTES} bytes"));
    }
    let lines: Vec<&str> = text.lines().collect();
    let failed = |(line, column, message): Problem| {
        json!({
            "problems": [{"severity": "error", "line": line, "column": column, "message": message}],
            "applies": false, "changes": [], "notes": [],
        })
    };
    let script = match parse(text, &lines) {
        Ok(x) => x,
        Err(p) => return Ok(failed(p)),
    };
    let before = model(s)?;
    // the renames on a private session holding a copy of the model
    let mut scratch = Session::new();
    scratch.model = Some(before.clone());
    let renamed = match run_renames(&mut scratch, &script) {
        Ok(r) => r,
        Err(e) => return Ok(failed(problem_of(&e))),
    };
    let mut next = model(&scratch)?.clone();
    let mut merged = match merge(&mut next, &script, &lines) {
        Ok(m) => m,
        Err(e) => return Ok(failed(problem_of(&e))),
    };
    mark_renamed(&mut merged.applied, &renamed);
    let after_renames = model(&scratch)?;
    let removed = crate::tmdl_effects::removed(after_renames, &next);
    merged.applied.extend(removed);
    let upgrade = Upgrade::of(text, &next).map(|u| u.json(&lines));
    let broken = broken(after_renames, &next, &script, &lines);
    let checked = validate(&next, &merged.checks, &lines);
    let mut problems: Vec<Value> = broken
        .iter()
        .take(MAX_PREVIEWED)
        .map(|(line, column, message)| {
            json!({"severity": "error", "line": line, "column": column, "message": message})
        })
        .collect();
    problems.extend(checked.problems);
    let changes: Vec<Value> = merged
        .applied
        .into_iter()
        .enumerate()
        .map(|(i, mut a)| {
            let renamed = a.get("action").and_then(Value::as_str) == Some("renamed");
            let old = scripted_of(&a, renamed).and_then(|o| object_text(before, &o));
            let new = scripted_of(&a, false).and_then(|o| object_text(&next, &o));
            let same = !renamed && old.is_some() && old == new;
            if let Some(o) = a.as_object_mut() {
                // the texts of the first changes only, the comparison for all
                if let Some(t) = old.filter(|_| i < MAX_PREVIEWED) {
                    o.insert("before".into(), json!(t));
                }
                if let Some(t) = new.filter(|_| i < MAX_PREVIEWED) {
                    o.insert("after".into(), json!(t));
                }
                if same {
                    o.insert("unchanged".into(), json!(true));
                }
            }
            a
        })
        .collect();
    let mut out = json!({
        "problems": problems,
        "applies": checked.errors.is_empty() && broken.is_empty(),
        "changes": changes,
        "notes": merged.notes,
    });
    if let Some(u) = upgrade {
        out["compatibility"] = u;
    }
    Ok(out)
}

/// `tmdl.format {script}`: the TMDL view's Format, the script laid out anew by the TMDL writer
/// ([`bicraft_tmdl::format_script`]); read-only, the model is not used.
pub(crate) fn tmdl_format(_s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["script"])?;
    let text = str_param(p, "script")?;
    if text.len() > MAX_SCRIPT_BYTES {
        return Err(format!("the script is larger than {MAX_SCRIPT_BYTES} bytes"));
    }
    let lines: Vec<&str> = text.lines().collect();
    if let Err(e) = bicraft_tmdl::read_script(text) {
        return Err(match e {
            bicraft_tmdl::Error::Syntax { line, message, .. } => format!(
                "the script does not parse, nothing was changed: line {line}, column {}: {message}",
                first_column(&lines, line)
            ),
            other => format!("the script does not parse, nothing was changed: {other}"),
        });
    }
    let out = bicraft_tmdl::format_script(text)?;
    let changed = out != text;
    Ok(json!({"script": out, "changed": changed}))
}
