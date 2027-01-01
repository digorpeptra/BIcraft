//! The data roles a custom visual takes, read from its package's `capabilities`: their names (in
//! the languages of its `stringResources`), kinds and limits, in the shape of a built-in type of
//! the catalog, so that the Build pane offers them as wells and the commands check a binding
//! against them as they do for a built-in visual. Nothing of the visual's script is read.
//!
//! The rules, from Microsoft Learn (docs/formats/pbiviz.md "Data roles"):
//!
//! - "Capabilities and properties of Power BI visuals": `dataRoles`, each a `name`, a
//!   `displayName` and a `kind`;
//! - "Understand data view mapping in Power BI visuals": each mapping of `dataViewMappings` whose
//!   `conditions` the fields meet gives the visual a data view; one condition met is enough, and
//!   a role a condition does not name takes any number of fields;
//! - "Add drill-down support": a role of `drilldown.roles` takes several fields, its limit then
//!   being per level;
//! - "Add the locale in Power BI for Power BI visuals": `displayNameKey` names a text of
//!   `stringResources`.
//!
//! A package is hostile input: what does not read is left out, and everything is capped.
//!
//! Role: parse visual type

use bicraft_report::Report;
use bicraft_visuals::{DataRole, RoleBound, RoleCondition, RoleKind, ValueKind, VisualType};
use serde_json::{Value, json};

/// Most data roles, mappings and conditions read of a package.
const MAX_ROLES: usize = 64;
const MAX_CONDITIONS: usize = 256;
/// Longest name shown, and description (characters).
const MAX_TEXT: usize = 200;
const MAX_DESCRIPTION: usize = 1000;
/// Most languages of one text.
const MAX_LOCALES: usize = 64;

/// The data roles of a custom visual.
#[derive(Debug, Clone)]
pub(crate) struct CustomRoles {
    /// The visual as a catalog type: its guid, its display name, its roles and conditions.
    pub visual_type: VisualType,
    /// What each role is called and what it says of itself, in the order of `data_roles`.
    texts: Vec<(Text, Option<Text>)>,
    /// The kinds of values each role prefers (`preferredTypes`), in the same order: a field of another kind is
    /// taken as well, so nothing is said of it.
    preferred: Vec<Vec<ValueKind>>,
}

/// A text of the package in the languages it has it in.
#[derive(Debug, Clone)]
struct Text {
    plain: String,
    by_locale: Vec<(String, String)>,
}

impl Text {
    /// The text `key` names in `strings` (`stringResources`), and `plain` where it has none.
    fn read(plain: &str, key: Option<&Value>, strings: Option<&Value>, max: usize) -> Self {
        let short = |s: &str| {
            s.chars()
                .filter(|c| !c.is_control())
                .take(max)
                .collect::<String>()
        };
        let by_locale = key
            .and_then(Value::as_str)
            .zip(strings.and_then(Value::as_object))
            .map(|(key, strings)| {
                strings
                    .iter()
                    .take(MAX_LOCALES)
                    .filter_map(|(locale, texts)| {
                        let t = texts.get(key)?.as_str().filter(|t| !t.trim().is_empty())?;
                        Some((locale.clone(), short(t)))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            plain: short(plain),
            by_locale,
        }
    }

    /// The text in the language `tag` (`fr-FR`): that locale's, else one of its language's, else
    /// the plain one.
    fn in_language(&self, tag: &str) -> &str {
        let language = |t: &str| {
            t.split(['-', '_'])
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
        };
        let of = |same: &dyn Fn(&str) -> bool| self.by_locale.iter().find(|(l, _)| same(l)).map(|(_, t)| t);
        of(&|l| l.eq_ignore_ascii_case(tag))
            .or_else(|| of(&|l| language(l) == language(tag)))
            .unwrap_or(&self.plain)
    }
}

impl CustomRoles {
    /// The roles the `.pbiviz.json` `doc` of visual `name` declares; `None` when it declares none
    /// or their names do not read, so that its fields are not checked.
    pub(crate) fn read(name: &str, doc: &Value) -> Option<Self> {
        let capabilities = doc.get("capabilities")?;
        let strings = doc.get("stringResources");
        let drills = capabilities
            .pointer("/drilldown/roles")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut data_roles: Vec<DataRole> = Vec::new();
        let mut texts = Vec::new();
        let mut preferred = Vec::new();
        for r in capabilities.get("dataRoles")?.as_array()?.iter().take(MAX_ROLES) {
            let role = r.get("name").and_then(Value::as_str)?;
            crate::report::check_any_role(role).ok()?;
            if data_roles.iter().any(|d| d.name.eq_ignore_ascii_case(role)) {
                continue;
            }
            let text = |key: &str| {
                r.get(key)
                    .and_then(Value::as_str)
                    .filter(|t| !t.trim().is_empty())
            };
            preferred.push(types_of(r.get("preferredTypes")));
            texts.push((
                Text::read(
                    text("displayName").unwrap_or(role),
                    r.get("displayNameKey"),
                    strings,
                    MAX_TEXT,
                ),
                text("description").map(|d| Text::read(d, r.get("descriptionKey"), strings, MAX_DESCRIPTION)),
            ));
            data_roles.push(DataRole {
                name: role.to_string(),
                kind: kind_of(r.get("kind")).unwrap_or(RoleKind::GroupingOrMeasure),
                min: 0,
                max: None,
                drill: drills
                    .iter()
                    .any(|d| d.as_str().is_some_and(|d| d.eq_ignore_ascii_case(role))),
                types: types_of(r.get("requiredTypes")),
            });
        }
        if data_roles.is_empty() {
            return None;
        }
        let role_conditions = conditions_of(capabilities.get("dataViewMappings"), &data_roles);
        for role in &mut data_roles {
            let bounds = || {
                role_conditions
                    .iter()
                    .map(|c| c.bounds.iter().find(|b| b.role == role.name))
            };
            role.min = bounds().map(|b| b.map_or(0, |b| b.min)).min().unwrap_or(0);
            // the most any condition allows; several levels in a drill role
            let most: Option<Vec<u32>> = bounds().map(|b| b.and_then(|b| b.max)).collect();
            let drill = role.drill;
            role.max = most.and_then(|m| m.into_iter().max()).filter(|_| !drill);
        }
        let display_name = doc
            .pointer("/visual/displayName")
            .and_then(Value::as_str)
            .filter(|d| !d.trim().is_empty())
            .map(|d| d.chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect());
        Some(Self {
            visual_type: VisualType {
                name: name.to_string(),
                display_name,
                roles: data_roles.iter().map(|r| r.name.clone()).collect(),
                objects: Vec::new(),
                roles_known: true,
                data_roles,
                role_conditions,
                required_roles: Vec::new(),
            },
            texts,
            preferred,
        })
    }

    /// The roles as the snapshot's `roles` lists them, named in the language `tag`: `{name,
    /// kind, max, drill, display_name, description?}`.
    pub(crate) fn json(&self, tag: &str) -> Value {
        self.visual_type
            .data_roles
            .iter()
            .zip(&self.texts)
            .zip(&self.preferred)
            .map(|((r, (name, description)), preferred)| {
                let mut o = json!({
                    "name": r.name,
                    "kind": r.kind,
                    "max": r.max,
                    "drill": r.drill,
                    "display_name": name.in_language(tag),
                });
                for (key, types) in [("required_types", &r.types), ("preferred_types", preferred)] {
                    if !types.is_empty() {
                        o[key] = json!(types);
                    }
                }
                if let Some(d) = description {
                    o["description"] = json!(d.in_language(tag));
                }
                o
            })
            .collect()
    }
}

/// The kind `value` names: a word of the capabilities schema.
fn kind_of(value: Option<&Value>) -> Option<RoleKind> {
    match value?.as_str()? {
        "Grouping" => Some(RoleKind::Grouping),
        "Measure" => Some(RoleKind::Measure),
        "GroupingOrMeasure" => Some(RoleKind::GroupingOrMeasure),
        _ => None,
    }
}

/// The kinds of values a list of type descriptors names (`[{"numeric": true}, {"dateTime": true}]`,
/// `requiredTypes` and `preferredTypes` of the capabilities schema); empty, any, when one of them is no kind
/// a column of the model has alone (a place, a picture).
fn types_of(list: Option<&Value>) -> Vec<ValueKind> {
    let mut out = Vec::new();
    for d in list
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_ROLES)
    {
        let on = |k: &str| d.get(k).is_some_and(|v| v != &Value::Bool(false) && !v.is_null());
        let kind = if on("text") {
            ValueKind::Text
        } else if on("numeric") || on("integer") {
            ValueKind::Number
        } else if on("dateTime") {
            ValueKind::Date
        } else if on("bool") {
            ValueKind::Boolean
        } else {
            return Vec::new();
        };
        if !out.contains(&kind) {
            out.push(kind);
        }
    }
    out
}

/// The combinations of fields a visual with `mappings` (`dataViewMappings`) gets data for: those
/// of any mapping. None when a mapping sets no condition: it takes any fields.
fn conditions_of(mappings: Option<&Value>, roles: &[DataRole]) -> Vec<RoleCondition> {
    // a list, or one object as some examples of the documentation write it
    let list = |v: &'_ Value| -> Vec<Value> {
        match v {
            Value::Array(a) => a.iter().take(MAX_CONDITIONS).cloned().collect(),
            Value::Object(_) => vec![v.clone()],
            _ => Vec::new(),
        }
    };
    let role = |name: &str| roles.iter().find(|r| r.name.eq_ignore_ascii_case(name));
    let mut out: Vec<RoleCondition> = Vec::new();
    for mapping in mappings.map(list).unwrap_or_default() {
        let conditions = mapping.get("conditions").map(list).unwrap_or_default();
        if conditions.is_empty() {
            // a single value is made of one field only, a condition set or not
            let Some(only) = mapping
                .pointer("/single/role")
                .and_then(Value::as_str)
                .and_then(role)
            else {
                return Vec::new();
            };
            out.push(RoleCondition {
                bounds: vec![RoleBound {
                    role: only.name.clone(),
                    min: 0,
                    max: Some(1),
                    kind: None,
                    related: false,
                }],
            });
            continue;
        }
        for c in &conditions {
            let bounds = c
                .as_object()
                .into_iter()
                .flatten()
                .take(MAX_ROLES)
                .filter_map(|(name, b)| {
                    let count = |key: &str| {
                        b.get(key)
                            .and_then(Value::as_f64)
                            .filter(|n| (0.0..=f64::from(u32::MAX)).contains(n))
                            .map(|n| n as u32)
                    };
                    Some(RoleBound {
                        role: role(name)?.name.clone(),
                        min: count("min").unwrap_or(0),
                        max: count("max"),
                        kind: kind_of(b.get("kind")),
                        related: b.get("areHierarchicallyRelated") == Some(&Value::Bool(true)),
                    })
                })
                .collect();
            out.push(RoleCondition { bounds });
            if out.len() >= MAX_CONDITIONS {
                return out;
            }
        }
    }
    out
}

/// The roles of the visual type `name`, when it is a custom visual the report embeds; `None` for
/// a built-in type and for BIcraft's own visuals, whose roles are known without their package.
pub(crate) fn of_type(r: &Report, name: Option<&str>) -> Option<VisualType> {
    let name = name?;
    if bicraft_visuals::visual(name).is_some() || crate::builtin_visuals::find(name).is_some() {
        return None;
    }
    let doc = crate::custom_visuals::document(r, name)?;
    CustomRoles::read(name, &doc).map(|c| c.visual_type)
}

/// The roles of every custom visual of the report that declares some ([`of_type`]).
pub(crate) fn all(r: &Report) -> Vec<VisualType> {
    crate::custom_visuals::names(r)
        .into_iter()
        .filter_map(|name| of_type(r, Some(name)))
        .collect()
}

/// [`of_type`] for visual `visual` (its name) of page `page`; `None` too when there is none.
pub(crate) fn of_visual(r: &Report, page: usize, visual: &str) -> Option<VisualType> {
    let page = r.pages.get(page)?;
    let at = crate::report::visual_index(page, visual).ok()?;
    of_type(r, page.visuals.get(at)?.visual_type.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(capabilities: Value) -> Option<CustomRoles> {
        CustomRoles::read(
            "viz1",
            &json!({"visual": {"displayName": "Viz"}, "capabilities": capabilities}),
        )
    }

    fn roles() -> Value {
        json!([
            {"name": "category", "displayName": "Category", "kind": "Grouping"},
            {"name": "measure", "displayName": "Values", "kind": "Measure"},
        ])
    }

    fn limits(c: &CustomRoles) -> Vec<(u32, Option<u32>)> {
        c.visual_type.data_roles.iter().map(|r| (r.min, r.max)).collect()
    }

    /// The kinds of values a role asks for: warned of when required, told only when preferred.
    #[test]
    fn a_role_says_the_kinds_of_values_it_takes() {
        let c = read(json!({"dataRoles": [
            {"name": "when", "kind": "Grouping", "requiredTypes": [{"dateTime": true}]},
            {"name": "size", "kind": "Measure", "requiredTypes": [{"numeric": true}, {"integer": true}],
             "preferredTypes": [{"integer": true}]},
            {"name": "where", "kind": "Grouping", "requiredTypes": [{"geography": {"city": true}}, {"text": true}]},
        ]}))
        .unwrap();
        let shown = c.json("en-US");
        assert_eq!(shown[0]["required_types"], json!(["date"]));
        assert_eq!(shown[1]["required_types"], json!(["number"]));
        assert_eq!(shown[1]["preferred_types"], json!(["number"]));
        assert_eq!(
            shown[2].get("required_types"),
            None,
            "a place may be a text or a number"
        );
        let model = bicraft_model::SemanticModel {
            tables: vec![bicraft_model::Table {
                name: "T".into(),
                columns: [
                    ("Day", bicraft_model::DataType::DateTime),
                    ("Town", bicraft_model::DataType::String),
                ]
                .map(|(name, data_type)| bicraft_model::Column {
                    name: name.into(),
                    data_type,
                    ..Default::default()
                })
                .to_vec(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let said = |role: &str, column: &str| {
            let field = bicraft_report::FieldBinding {
                role: role.into(),
                field: bicraft_report::FieldRef::Column {
                    table: "T".into(),
                    column: column.into(),
                },
                display_name: None,
                show_as: None,
            };
            let typed = crate::roles::Typed {
                name: Some("viz1"),
                custom: Some(&c.visual_type),
            };
            crate::roles::check_bindings(Some(&model), typed, &[field])
                .into_iter()
                .filter(|i| i.message.contains("takes dates"))
                .count()
        };
        assert_eq!(
            (said("when", "Town"), said("when", "Day"), said("where", "Town")),
            (1, 0, 0)
        );
    }

    /// A role's limit is the most fields one of the conditions takes, and none when a mapping
    /// takes any.
    #[test]
    fn limits_come_from_the_conditions_of_every_mapping() {
        let of = |mappings: Value| read(json!({"dataRoles": roles(), "dataViewMappings": mappings})).unwrap();
        // the two combinations of the documentation's example
        let two = json!([{"conditions": [
            {"category": {"min": 1, "max": 1}, "measure": {"min": 0, "max": 2}},
            {"category": {"min": 2, "max": 2}, "measure": {"min": 0, "max": 1}},
        ], "categorical": {}}]);
        let c = of(two.clone());
        assert_eq!(limits(&c), [(1, Some(2)), (0, Some(2))]);
        assert_eq!(c.visual_type.role_conditions.len(), 2);
        // a role a condition does not name takes any number
        let open = json!([{"conditions": [{"category": {"max": 1}}, {"measure": {"max": 1}}], "table": {}}]);
        assert_eq!(limits(&of(open)), [(0, None), (0, None)]);
        // a second mapping without conditions takes any fields
        let mut both = two.as_array().unwrap().clone();
        both.push(json!({"table": {"rows": {}}}));
        let c = of(json!(both));
        assert_eq!(limits(&c), [(0, None), (0, None)]);
        assert!(c.visual_type.role_conditions.is_empty());
        // one mapping written as an object; a single value is one field
        let one = json!({"conditions": [{"category": {"max": 1}, "measure": {"max": 1}}], "categorical": {}});
        assert_eq!(limits(&of(one)), [(0, Some(1)), (0, Some(1))]);
        let single = json!([{"single": {"role": "measure"}}]);
        assert_eq!(limits(&of(single)), [(0, None), (0, Some(1))]);
        // a drill role takes a field per level, whatever its limit
        let c = read(
            json!({"dataRoles": roles(), "dataViewMappings": two, "drilldown": {"roles": ["category"]}}),
        )
        .unwrap();
        assert_eq!(limits(&c), [(1, None), (0, Some(2))]);
        assert!(c.visual_type.data_roles[0].drill && !c.visual_type.data_roles[1].drill);
    }

    #[test]
    fn a_role_is_named_in_the_language_of_the_window() {
        let doc = json!({
            "capabilities": {"dataRoles": [
                {"name": "a", "displayName": "Task", "displayNameKey": "Role_a",
                 "description": "What to do", "descriptionKey": "About_a", "kind": "Grouping"},
                {"name": "b", "displayName": "Length", "displayNameKey": "Role_b", "kind": "Measure"},
                {"name": "c", "kind": "?"},
            ]},
            "stringResources": {
                "fr-FR": {"Role_a": "Tâche", "About_a": "Quoi faire", "Role_b": " "},
                "pt-BR": {"Role_a": "Tarefa"},
            },
        });
        let c = CustomRoles::read("viz1", &doc).unwrap();
        let names = |tag: &str| -> Vec<String> {
            c.json(tag)
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["display_name"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(names("en-US"), ["Task", "Length", "c"]);
        assert_eq!(names("fr-FR"), ["Tâche", "Length", "c"]);
        // another country's texts of the same language serve
        assert_eq!(names("fr-CA")[0], "Tâche");
        assert_eq!(names("pt-PT")[0], "Tarefa");
        assert_eq!(names("de-DE")[0], "Task");
        let j = c.json("fr-FR");
        assert_eq!(j[0]["description"], "Quoi faire");
        assert_eq!(j[0]["kind"], "grouping");
        assert_eq!(j[2]["kind"], "grouping_or_measure");
        assert!(j[1].get("description").is_none());
    }

    #[test]
    fn capabilities_that_do_not_read_are_no_roles() {
        for c in [
            json!(null),
            json!({}),
            json!({"dataRoles": {}}),
            json!({"dataRoles": []}),
            json!({"dataRoles": [3]}),
            json!({"dataRoles": [{"name": "a\u{0}b"}]}),
            json!({"dataRoles": [{"name": "x".repeat(5000)}]}),
        ] {
            assert!(read(c.clone()).is_none(), "{c}");
        }
        for mappings in [
            json!(3),
            json!([null, 3, {"conditions": 4}]),
            json!([{"conditions": [null, {"category": 3}, {"measure": {"min": -1, "max": 1e300}}]}]),
            json!([{"conditions": [{"category": {"min": "a", "max": null}}]}]),
        ] {
            let c = read(json!({"dataRoles": roles(), "dataViewMappings": mappings})).unwrap();
            assert_eq!(c.visual_type.data_roles.len(), 2, "{mappings}");
        }
        let many: Vec<Value> = (0..500)
            .map(|i| json!({"name": format!("r{i}"), "kind": "Measure"}))
            .collect();
        let c = read(json!({"dataRoles": many})).unwrap();
        assert_eq!(c.visual_type.data_roles.len(), MAX_ROLES);
    }
}
