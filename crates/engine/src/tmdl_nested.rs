//! The objects of a TMDL script applied alone: those indented under a `ref` (a KPI under `ref measure`, a
//! column of a table under `ref perspective`, an annotation anywhere), at any depth. The object named by
//! `ref` stays as it is; what is under it replaces the object of its kind and name, or is added
//! (docs/formats/tmdl-view.md, "Nested objects under `ref`").
//! Role: merge tmdl

use bicraft_model::{Annotation, Properties, SemanticModel, Table, TablePermission};
use bicraft_tmdl::{NestedKind, ScriptEntry, ScriptMember};
use serde_json::{Map, Value, json};

use crate::edit;
use crate::tmdl_script::{DaxCheck, Merged, name_eq};

/// What can be applied alone under a `ref`, by the kind of the object it names; annotations and extended and
/// changed properties go under all of them ([`EVERYWHERE`]).
const ALONE: &[(&str, &[&str])] = &[
    ("model", &[]),
    (
        "table",
        &["refreshPolicy", "defaultDetailRowsDefinition", "calendar"],
    ),
    (
        "measure",
        &["kpi", "formatStringDefinition", "detailRowsDefinition"],
    ),
    ("column", &["variation", "alternateOf", "relatedColumnDetails"]),
    ("hierarchy", &["level"]),
    ("level", &[]),
    ("partition", &["dataCoverageDefinition"]),
    ("calendar", &[]),
    (
        "calculationGroup",
        &[
            "calculationItem",
            "noSelectionExpression",
            "multipleOrEmptySelectionExpression",
        ],
    ),
    ("calculationItem", &["formatStringDefinition"]),
    ("kpi", &[]),
    ("variation", &[]),
    ("relationship", &[]),
    ("expression", &[]),
    ("function", &[]),
    ("dataSource", &[]),
    ("queryGroup", &[]),
    ("role", &["tablePermission", "member"]),
    ("tablePermission", &["columnPermission"]),
    ("perspective", &["perspectiveTable"]),
    (
        "perspectiveTable",
        &["perspectiveColumn", "perspectiveMeasure", "perspectiveHierarchy"],
    ),
    ("perspectiveColumn", &[]),
    ("perspectiveMeasure", &[]),
    ("perspectiveHierarchy", &[]),
    ("cultureInfo", &["linguisticMetadata"]),
];

const EVERYWHERE: &[&str] = &["annotation", "extendedProperty", "changedProperty"];

/// The DAX of a nested object: the kind, and the keys its expressions are under.
const EXPRESSIONS: &[(&str, &[&str])] = &[
    (
        "kpi",
        &["targetExpression", "statusExpression", "trendExpression"],
    ),
    ("formatStringDefinition", &["expression"]),
    ("detailRowsDefinition", &["expression"]),
    ("defaultDetailRowsDefinition", &["expression"]),
    ("noSelectionExpression", &["expression"]),
    ("multipleOrEmptySelectionExpression", &["expression"]),
    ("calculationItem", &["expression"]),
];

/// Something a nested object names, looked for once the whole script is merged.
pub(crate) struct Wanted {
    pub(crate) line: usize,
    /// `` level `Year` `` or `` perspective `Lite` ``, for the message.
    owner: String,
    table: String,
    /// The column, measure or hierarchy of the table; the table itself without one.
    member: Option<(&'static str, String)>,
}

impl Wanted {
    /// What `m` lacks of it, for a message.
    pub(crate) fn missing(&self, m: &SemanticModel) -> Option<String> {
        let Some(t) = m.tables.iter().find(|t| name_eq(&t.name, &self.table)) else {
            return Some(format!("{}: the model has no table `{}`", self.owner, self.table));
        };
        let (what, name) = self.member.as_ref()?;
        let there = match *what {
            "column" => t.columns.iter().any(|c| name_eq(&c.name, name)),
            "measure" => t.measures.iter().any(|x| name_eq(&x.name, name)),
            _ => found(&t.extra, "hierarchies", "name", name).is_some(),
        };
        (!there).then(|| format!("{}: table `{}` has no {what} `{name}`", self.owner, self.table))
    }
}

/// An object as the model holds it: its annotations apart, unless they are with the rest.
struct Object<'a> {
    annotations: Option<&'a mut Vec<Annotation>>,
    rest: &'a mut Properties,
}

/// The same, as the script gives it.
#[derive(Clone, Copy)]
struct Given<'a> {
    annotations: &'a [Annotation],
    rest: &'a Properties,
}

/// Where the walk is: what an applied entry and a message say of it.
struct Place<'a> {
    kind: &'static str,
    /// The entry's `parent`: `{kind, name, parent?}`.
    parent: Value,
    table: Option<&'a str>,
}

fn text<'v>(v: &'v Value, key: &str) -> &'v str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn found<'v>(o: &'v Properties, key: &str, name_key: &str, name: &str) -> Option<&'v Value> {
    o.get(key)?
        .as_array()?
        .iter()
        .find(|v| name_eq(text(v, name_key), name))
}

/// The walk over one script's nested objects.
pub(crate) struct Nested<'o> {
    pub(crate) out: &'o mut Merged,
}

impl Nested<'_> {
    fn wrong(&mut self, line: usize, message: String) {
        self.out.errors.push((line, message));
    }

    /// The members of `ref table T` that are not a whole column, measure, hierarchy, partition or calculation
    /// group: `t` in the model, `src` in the script.
    pub(crate) fn member(&mut self, t: &mut Table, src: &Table, m: &ScriptMember) {
        let table = t.name.clone();
        let name = m.name.clone().unwrap_or_default();
        let whole = Given {
            annotations: &src.annotations,
            rest: &src.extra,
        };
        let on_table = Place {
            kind: "table",
            parent: json!({"kind": "table", "name": table}),
            table: Some(&table),
        };
        if !m.is_ref {
            let mut to = Object {
                annotations: Some(&mut t.annotations),
                rest: &mut t.extra,
            };
            return self.one(&mut to, whole, &on_table, m);
        }
        let place = |kind| Place {
            kind,
            parent: json!({"kind": m.kind, "name": name}),
            table: Some(table.as_str()),
        };
        macro_rules! typed {
            ($list:ident, $kind:literal, $x:ident => $annotations:expr, $s:ident => $given:expr) => {{
                let to = t.$list.iter_mut().find(|x| name_eq(&x.name, &name));
                let from = src.$list.iter().find(|x| name_eq(&x.name, &name));
                match (to, from) {
                    (Some($x), Some($s)) => {
                        let mut to = Object {
                            annotations: $annotations,
                            rest: &mut $x.extra,
                        };
                        let from = Given {
                            annotations: $given,
                            rest: &$s.extra,
                        };
                        self.all(&mut to, from, &place($kind), &m.children);
                    }
                    _ => self.wrong(
                        m.line,
                        format!(
                            "ref {} `{name}`: table `{table}` has no {} `{name}`",
                            $kind, $kind
                        ),
                    ),
                }
            }};
        }
        match m.kind.as_str() {
            "measure" => {
                typed!(measures, "measure", x => Some(&mut x.annotations), s => &s.annotations);
            }
            "column" => {
                typed!(columns, "column", x => Some(&mut x.annotations), s => &s.annotations);
            }
            "partition" => typed!(partitions, "partition", x => None, s => &[]),
            _ => {
                let mut to = Object {
                    annotations: Some(&mut t.annotations),
                    rest: &mut t.extra,
                };
                self.deeper(&mut to, whole, &on_table, m);
            }
        }
    }

    /// The objects under a `ref` at the top of the script that is no table: a perspective, a role, the model…
    pub(crate) fn entry(&mut self, next: &mut SemanticModel, script: &SemanticModel, e: &ScriptEntry) {
        let name = e.name.clone().unwrap_or_default();
        let kind = bicraft_tmdl::nested_kind(&e.kind);
        let Some(kind) = kind.filter(|k| ALONE.iter().any(|(p, _)| *p == k.keyword)) else {
            let what = &e.kind;
            return self.wrong(e.line, format!("nothing can be applied alone under `ref {what}`"));
        };
        let place = Place {
            kind: kind.keyword,
            parent: json!({"kind": e.kind, "name": name}),
            table: None,
        };
        macro_rules! typed {
            ($list:ident) => {{
                let to = next.$list.iter_mut().find(|x| name_eq(&x.name, &name));
                let from = script.$list.iter().find(|x| name_eq(&x.name, &name));
                if let (Some(to), Some(from)) = (to, from) {
                    let mut to = Object {
                        annotations: Some(&mut to.annotations),
                        rest: &mut to.extra,
                    };
                    let from = Given {
                        annotations: &from.annotations,
                        rest: &from.extra,
                    };
                    return self.all(&mut to, from, &place, &e.members);
                }
            }};
        }
        match kind.keyword {
            "model" => {
                let mut to = Object {
                    annotations: Some(&mut next.annotations),
                    rest: &mut next.extra,
                };
                let from = Given {
                    annotations: &script.annotations,
                    rest: &script.extra,
                };
                return self.all(&mut to, from, &place, &e.members);
            }
            "relationship" => typed!(relationships),
            "expression" => typed!(expressions),
            "role" => {
                let to = next.roles.iter_mut().find(|x| name_eq(&x.name, &name));
                let from = script.roles.iter().find(|x| name_eq(&x.name, &name));
                if let (Some(to), Some(from)) = (to, from) {
                    let (permissions, rest): (Vec<&ScriptMember>, _) =
                        e.members.iter().partition(|m| m.kind == "tablepermission");
                    for m in permissions {
                        self.permission(&mut to.table_permissions, &from.table_permissions, &place, m);
                    }
                    let mut to = Object {
                        annotations: Some(&mut to.annotations),
                        rest: &mut to.extra,
                    };
                    let from = Given {
                        annotations: &from.annotations,
                        rest: &from.extra,
                    };
                    for m in rest {
                        self.under(&mut to, from, &place, m);
                    }
                    return;
                }
            }
            _ => {
                let to = next
                    .extra
                    .get_mut(kind.key)
                    .and_then(Value::as_array_mut)
                    .and_then(|l| {
                        l.iter_mut()
                            .find(|v| name_eq(text(v, kind.name_key.unwrap_or("name")), &name))
                    })
                    .and_then(Value::as_object_mut);
                let from = found(&script.extra, kind.key, kind.name_key.unwrap_or("name"), &name);
                if let (Some(rest), Some(from)) = (to, from.and_then(Value::as_object)) {
                    let mut to = Object {
                        annotations: None,
                        rest,
                    };
                    return self.all(&mut to, json_given(from), &place, &e.members);
                }
            }
        }
        let keyword = kind.keyword;
        self.wrong(
            e.line,
            format!("ref {keyword} `{name}`: the model has no {keyword} `{name}`"),
        );
    }

    /// A row filter of a role, whole or under `ref`.
    fn permission(
        &mut self,
        to: &mut Vec<TablePermission>,
        from: &[TablePermission],
        role: &Place<'_>,
        m: &ScriptMember,
    ) {
        let table = m.name.clone().unwrap_or_default();
        let Some(given) = from.iter().find(|x| name_eq(&x.table, &table)) else {
            return self.wrong(
                m.line,
                format!("internal: the permission on `{table}` was not read"),
            );
        };
        let there = to.iter_mut().find(|x| name_eq(&x.table, &table));
        if m.is_ref {
            let Some(there) = there else {
                let role = text(&role.parent, "name");
                return self.wrong(
                    m.line,
                    format!("ref tablePermission `{table}`: role `{role}` has none on `{table}`"),
                );
            };
            let place = Place {
                kind: "tablePermission",
                parent: json!({"kind": m.kind, "name": table, "parent": role.parent}),
                table: Some(&table),
            };
            let mut to = Object {
                annotations: None,
                rest: &mut there.extra,
            };
            return self.all(&mut to, json_given(&given.extra), &place, &m.children);
        }
        self.out.wanted.push(Wanted {
            line: m.line,
            owner: format!("role `{}`", text(&role.parent, "name")),
            table: table.clone(),
            member: None,
        });
        if let Some(filter) = &given.filter_expression {
            self.out.checks.push(DaxCheck {
                object: format!("row filter of role `{}` on `{table}`", text(&role.parent, "name")),
                expression: filter.clone(),
                table: Some(table.clone()),
                function: None,
                line: m.line,
            });
        }
        let replaced = there.is_some();
        match there {
            Some(there) => *there = given.clone(),
            None => to.push(given.clone()),
        }
        self.said(role, m, replaced);
    }

    fn all(&mut self, to: &mut Object<'_>, from: Given<'_>, place: &Place<'_>, members: &[ScriptMember]) {
        for m in members {
            self.under(to, from, place, m);
        }
    }

    fn under(&mut self, to: &mut Object<'_>, from: Given<'_>, place: &Place<'_>, m: &ScriptMember) {
        if m.is_ref {
            self.deeper(to, from, place, m);
        } else {
            self.one(to, from, place, m);
        }
    }

    /// `ref` inside a `ref`: the objects under it.
    fn deeper(&mut self, to: &mut Object<'_>, from: Given<'_>, place: &Place<'_>, m: &ScriptMember) {
        let name = m.name.clone().unwrap_or_default();
        let Some(kind) = bicraft_tmdl::nested_kind(&m.kind) else {
            return self.refused(place, m);
        };
        let find = |v: &Value| kind.name_key.is_some_and(|k| name_eq(text(v, k), &name));
        let there = match to.rest.get_mut(kind.key) {
            Some(Value::Object(o)) if kind.single => Some(o),
            Some(Value::Array(l)) => l.iter_mut().find(|v| find(v)).and_then(Value::as_object_mut),
            _ => None,
        };
        let given = match from.rest.get(kind.key) {
            Some(Value::Object(o)) if kind.single => Some(o),
            Some(Value::Array(l)) => l.iter().find(|v| find(v)).and_then(Value::as_object),
            _ => None,
        };
        let (Some(rest), Some(given)) = (there, given) else {
            let (keyword, owner) = (kind.keyword, title(&place.parent));
            let what = if kind.single {
                keyword.to_string()
            } else {
                format!("{keyword} `{name}`")
            };
            return self.wrong(m.line, format!("ref {what}: {owner} has no {what}"));
        };
        let mut parent = json!({"kind": m.kind, "name": name});
        if place.kind != "table" {
            parent["parent"] = place.parent.clone();
        }
        let table = if kind.keyword == "perspectiveTable" {
            Some(name.as_str())
        } else {
            place.table
        };
        let inner = Place {
            kind: kind.keyword,
            parent,
            table,
        };
        let mut to = Object {
            annotations: None,
            rest,
        };
        self.all(&mut to, json_given(given), &inner, &m.children);
    }

    fn refused(&mut self, place: &Place<'_>, m: &ScriptMember) {
        let known = ALONE
            .iter()
            .find(|(p, _)| *p == place.kind)
            .map_or(&[][..], |(_, l)| l);
        let list: Vec<&str> = known.iter().chain(EVERYWHERE).copied().collect();
        let (what, owner) = (&m.kind, place.kind);
        self.wrong(
            m.line,
            format!(
                "a `{what}` under `ref {owner}` cannot be applied alone ({} can): script the whole {owner}",
                list.join(", ")
            ),
        );
    }

    /// One object of the script put in the object that holds it.
    fn one(&mut self, to: &mut Object<'_>, from: Given<'_>, place: &Place<'_>, m: &ScriptMember) {
        let kind = bicraft_tmdl::nested_kind(&m.kind).filter(|k| {
            let here = ALONE
                .iter()
                .any(|(p, l)| *p == place.kind && l.contains(&k.keyword));
            here || EVERYWHERE.contains(&k.keyword)
        });
        let Some(kind) = kind else {
            return self.refused(place, m);
        };
        let name = m.name.clone().unwrap_or_default();
        if kind.keyword == "annotation"
            && let Some(list) = to.annotations.as_deref_mut()
        {
            let Some(given) = from.annotations.iter().find(|a| name_eq(&a.name, &name)) else {
                return self.wrong(m.line, format!("internal: annotation `{name}` was not read"));
            };
            let replaced = crate::tmdl_script::replace_by_name(list, given, |a| &a.name);
            return self.said(place, m, replaced);
        }
        let Some(given) = from.rest.get(kind.key) else {
            return self.wrong(m.line, format!("internal: {} was not read", kind.keyword));
        };
        if kind.single {
            self.checks(kind.keyword, given, place, m);
            let replaced = to.rest.insert(kind.key.into(), given.clone()).is_some();
            return self.said(place, m, replaced);
        }
        // (a changed property has no name: the property it is about tells one from another)
        let name_key = kind.name_key.unwrap_or("property");
        let items: Vec<&Value> = given
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| kind.name_key.is_none() || name_eq(text(v, name_key), &name))
            .collect();
        if items.is_empty() {
            return self.wrong(
                m.line,
                format!("internal: {} `{name}` was not read", kind.keyword),
            );
        }
        let mut replaced = false;
        for item in items {
            self.checks(kind.keyword, item, place, m);
            let list = to
                .rest
                .entry(kind.key)
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(list) = list {
                replaced = put(list, item.clone(), kind, name_key);
            }
        }
        self.said(place, m, replaced);
    }

    /// The DAX of the object, and what it names, looked at once the script is merged.
    fn checks(&mut self, kind: &str, v: &Value, place: &Place<'_>, m: &ScriptMember) {
        let name = m.name.clone().unwrap_or_default();
        let owner = title(&place.parent);
        let mut dax = |what: String, x: Option<&Value>| {
            if let Some(expression) = x.and_then(bicraft_dax::udf::expression_text) {
                self.out.checks.push(DaxCheck {
                    object: what,
                    expression,
                    table: place.table.map(str::to_string),
                    function: None,
                    line: m.line,
                });
            }
        };
        for (_, keys) in EXPRESSIONS.iter().filter(|(k, _)| *k == kind) {
            for key in *keys {
                let what = match kind {
                    "kpi" => {
                        let of = edit::dax_measure(text(&place.parent, "name"));
                        format!("{key} of the KPI of measure {of}")
                    }
                    "calculationItem" => {
                        format!(
                            "calculation item `{name}` of `{}`",
                            place.table.unwrap_or_default()
                        )
                    }
                    _ => format!("{kind} of {owner}"),
                };
                dax(what, v.get(*key));
            }
        }
        if kind == "calculationItem" {
            let format = v.get("formatStringDefinition").and_then(|f| f.get("expression"));
            dax(format!("format string of calculation item `{name}`"), format);
        }
        let mut wants = |line: usize, owner: String, table: &str, member| {
            self.out.wanted.push(Wanted {
                line,
                owner,
                table: table.to_string(),
                member,
            });
        };
        let member = |kind: &str, name: &str| {
            let what = match kind {
                "perspectiveMeasure" | "measures" => "measure",
                "perspectiveHierarchy" | "hierarchies" => "hierarchy",
                _ => "column",
            };
            Some((what, name.to_string()))
        };
        match kind {
            "level" => wants(
                m.line,
                format!("level `{name}`"),
                place.table.unwrap_or_default(),
                member("column", text(v, "column")),
            ),
            "perspectiveTable" => {
                wants(m.line, owner.clone(), &name, None);
                for key in ["columns", "measures", "hierarchies"] {
                    for x in v.get(key).and_then(Value::as_array).into_iter().flatten() {
                        wants(m.line, owner.clone(), &name, member(key, text(x, "name")));
                    }
                }
            }
            "perspectiveColumn" | "perspectiveMeasure" | "perspectiveHierarchy" => wants(
                m.line,
                title(place.parent.get("parent").unwrap_or(&place.parent)),
                place.table.unwrap_or_default(),
                member(kind, &name),
            ),
            _ => {}
        }
    }

    fn said(&mut self, place: &Place<'_>, m: &ScriptMember, replaced: bool) {
        let mut entry = Map::new();
        entry.insert("kind".into(), json!(m.kind));
        if let Some(t) = place.table.filter(|_| place.parent.get("parent").is_none()) {
            entry.insert("table".into(), json!(t));
        }
        entry.insert("parent".into(), place.parent.clone());
        entry.insert(
            "action".into(),
            json!(if replaced { "replaced" } else { "added" }),
        );
        if let Some(n) = &m.name {
            entry.insert("name".into(), json!(n));
        }
        self.out.applied.push(Value::Object(entry));
    }
}

fn json_given(rest: &Properties) -> Given<'_> {
    Given {
        annotations: &[],
        rest,
    }
}

/// `` measure `Total` ``.
fn title(parent: &Value) -> String {
    let kind = text(parent, "kind");
    let kind = bicraft_tmdl::nested_kind(kind).map_or(kind, |k| k.keyword);
    match text(parent, "name") {
        "" => kind.to_string(),
        name => format!("{kind} `{name}`"),
    }
}

/// Replaces (by name) or adds `item`. A level and a calculation item keep the `ordinal` of the one they
/// replace, and a new one takes the next. Whether it replaced.
fn put(list: &mut Vec<Value>, mut item: Value, kind: NestedKind, name_key: &str) -> bool {
    let next = list.len();
    let at = list
        .iter_mut()
        .find(|v| name_eq(text(v, name_key), text(&item, name_key)));
    if matches!(kind.keyword, "level" | "calculationItem")
        && let Some(o) = item.as_object_mut()
        && let Some(ordinal) = at
            .as_ref()
            .map_or(Some(json!(next)), |v| v.get("ordinal").cloned())
    {
        o.insert("ordinal".into(), ordinal);
    }
    match at {
        Some(at) => {
            *at = item;
            true
        }
        None => {
            list.push(item);
            false
        }
    }
}
