//! INFO functions of the preview evaluator ([`super`]) over the objects the model keeps as TMSL does:
//! roles and their permissions, perspectives, cultures and translations, hierarchies and levels,
//! calculation groups, calendars, KPIs, annotations and the like. Tables, columns, measures,
//! partitions, relationships and the model itself are in [`super::info`].
//!
//! Role: evaluate dax-expression table
//!
//! The model is read as its TMSL document (`bicraft_tmsl::to_value`): every object becomes a [`Node`],
//! numbered per kind in the document's order, which is how [`super::info`] numbers tables, columns,
//! measures, partitions and relationships, so the identifiers of all the functions agree. A column
//! ([`bicraft_dax::info::info_columns`]) is an identifier of an owner or of an object named, a code, or
//! the property of its name; what the engine alone knows is blank: times, states, storage, and the
//! secrets of a data source. Codes and properties: `docs/formats/metadata-sqlitedb.md` ([MS-SSAS-T] and
//! the public TOM reference).
//!
//! Under View as or a server's model roles these functions are refused: which of these objects a
//! role may see is not settled (`role_metadata.rs`).

use std::collections::HashMap;

use bicraft_dax::info::{InfoType, info_columns};
use bicraft_model::SemanticModel;
use serde_json::Value;

use super::V;
use super::info::expression_text;

/// The TOM `ObjectType` codes of the objects read here.
mod kind {
    pub const MODEL: i64 = 1;
    pub const DATA_SOURCE: i64 = 2;
    pub const TABLE: i64 = 3;
    pub const COLUMN: i64 = 4;
    pub const PARTITION: i64 = 6;
    pub const RELATIONSHIP: i64 = 7;
    pub const MEASURE: i64 = 8;
    pub const HIERARCHY: i64 = 9;
    pub const LEVEL: i64 = 10;
    pub const KPI: i64 = 12;
    pub const CULTURE: i64 = 13;
    pub const LINGUISTIC_METADATA: i64 = 15;
    pub const PERSPECTIVE: i64 = 29;
    pub const PERSPECTIVE_TABLE: i64 = 30;
    pub const PERSPECTIVE_COLUMN: i64 = 31;
    pub const PERSPECTIVE_HIERARCHY: i64 = 32;
    pub const PERSPECTIVE_MEASURE: i64 = 33;
    pub const ROLE: i64 = 34;
    pub const MEMBER: i64 = 35;
    pub const TABLE_PERMISSION: i64 = 36;
    pub const VARIATION: i64 = 37;
    pub const EXPRESSION: i64 = 41;
    pub const COLUMN_PERMISSION: i64 = 42;
    pub const DETAIL_ROWS: i64 = 43;
    pub const RELATED_COLUMN_DETAILS: i64 = 44;
    pub const GROUP_BY_COLUMN: i64 = 45;
    pub const CALCULATION_GROUP: i64 = 46;
    pub const CALCULATION_ITEM: i64 = 47;
    pub const ALTERNATE_OF: i64 = 48;
    pub const REFRESH_POLICY: i64 = 49;
    pub const FORMAT_STRING: i64 = 50;
    pub const QUERY_GROUP: i64 = 51;
    pub const DATA_COVERAGE: i64 = 58;
    pub const SELECTION_EXPRESSION: i64 = 59;
    pub const CALENDAR: i64 = 60;
    pub const CALENDAR_GROUP: i64 = 61;
    pub const CALENDAR_COLUMN: i64 = 62;
    pub const FUNCTION: i64 = 63;
    // (no object points at these three: the numbers are ours)
    pub const ANNOTATION: i64 = 1001;
    pub const EXTENDED_PROPERTY: i64 = 1002;
    pub const CHANGED_PROPERTY: i64 = 1003;
    pub const EXCLUDED_ARTIFACT: i64 = 1004;
}

use kind as k;

/// The collections and objects of an object, by its kind: the TMSL property and what it holds.
fn children(of: i64) -> &'static [(&'static str, i64)] {
    match of {
        k::MODEL => &[
            ("tables", k::TABLE),
            ("relationships", k::RELATIONSHIP),
            ("dataSources", k::DATA_SOURCE),
            ("cultures", k::CULTURE),
            ("perspectives", k::PERSPECTIVE),
            ("roles", k::ROLE),
            ("expressions", k::EXPRESSION),
            ("queryGroups", k::QUERY_GROUP),
            ("functions", k::FUNCTION),
        ],
        k::TABLE => &[
            ("columns", k::COLUMN),
            ("partitions", k::PARTITION),
            ("measures", k::MEASURE),
            ("hierarchies", k::HIERARCHY),
            ("calendars", k::CALENDAR),
            ("calculationGroup", k::CALCULATION_GROUP),
            ("refreshPolicy", k::REFRESH_POLICY),
            ("defaultDetailRowsDefinition", k::DETAIL_ROWS),
        ],
        k::COLUMN => &[
            ("variations", k::VARIATION),
            ("relatedColumnDetails", k::RELATED_COLUMN_DETAILS),
            ("alternateOf", k::ALTERNATE_OF),
        ],
        k::RELATED_COLUMN_DETAILS => &[("groupByColumns", k::GROUP_BY_COLUMN)],
        k::PARTITION => &[("dataCoverageDefinition", k::DATA_COVERAGE)],
        k::MEASURE => &[
            ("kpi", k::KPI),
            ("detailRowsDefinition", k::DETAIL_ROWS),
            ("formatStringDefinition", k::FORMAT_STRING),
        ],
        k::HIERARCHY => &[("levels", k::LEVEL)],
        k::CALENDAR => &[("calendarColumnGroups", k::CALENDAR_GROUP)],
        k::CALENDAR_GROUP => &[
            ("primaryColumn", k::CALENDAR_COLUMN),
            ("associatedColumns", k::CALENDAR_COLUMN),
            ("columns", k::CALENDAR_COLUMN),
        ],
        k::CALCULATION_GROUP => &[
            ("calculationItems", k::CALCULATION_ITEM),
            ("multipleOrEmptySelectionExpression", k::SELECTION_EXPRESSION),
            ("noSelectionExpression", k::SELECTION_EXPRESSION),
        ],
        k::CALCULATION_ITEM | k::SELECTION_EXPRESSION => &[("formatStringDefinition", k::FORMAT_STRING)],
        k::CULTURE => &[("linguisticMetadata", k::LINGUISTIC_METADATA)],
        k::PERSPECTIVE => &[("tables", k::PERSPECTIVE_TABLE)],
        k::PERSPECTIVE_TABLE => &[
            ("columns", k::PERSPECTIVE_COLUMN),
            ("hierarchies", k::PERSPECTIVE_HIERARCHY),
            ("measures", k::PERSPECTIVE_MEASURE),
        ],
        k::ROLE => &[("members", k::MEMBER), ("tablePermissions", k::TABLE_PERMISSION)],
        k::TABLE_PERMISSION => &[("columnPermissions", k::COLUMN_PERMISSION)],
        _ => &[],
    }
}

/// The collections any object may have.
const ANYWHERE: &[(&str, i64)] = &[
    ("annotations", k::ANNOTATION),
    ("extendedProperties", k::EXTENDED_PROPERTY),
    ("changedProperties", k::CHANGED_PROPERTY),
    ("excludedArtifacts", k::EXCLUDED_ARTIFACT),
];

/// What an INFO function lists.
enum Listed {
    Objects(i64),
    Translations,
}

fn listed(up: &str) -> Option<Listed> {
    Some(Listed::Objects(match up {
        "INFO.ALTERNATEOFDEFINITIONS" => k::ALTERNATE_OF,
        "INFO.ANNOTATIONS" => k::ANNOTATION,
        "INFO.CALCULATIONGROUPS" => k::CALCULATION_GROUP,
        "INFO.CALCULATIONITEMS" => k::CALCULATION_ITEM,
        "INFO.CALENDARCOLUMNGROUPS" => k::CALENDAR_GROUP,
        "INFO.CALENDARCOLUMNREFERENCES" => k::CALENDAR_COLUMN,
        "INFO.CALENDARS" => k::CALENDAR,
        "INFO.CHANGEDPROPERTIES" => k::CHANGED_PROPERTY,
        "INFO.COLUMNPERMISSIONS" => k::COLUMN_PERMISSION,
        "INFO.CULTURES" => k::CULTURE,
        "INFO.DATACOVERAGEDEFINITIONS" => k::DATA_COVERAGE,
        "INFO.DATASOURCES" => k::DATA_SOURCE,
        "INFO.DETAILROWSDEFINITIONS" => k::DETAIL_ROWS,
        "INFO.EXCLUDEDARTIFACTS" => k::EXCLUDED_ARTIFACT,
        "INFO.EXPRESSIONS" => k::EXPRESSION,
        "INFO.EXTENDEDPROPERTIES" => k::EXTENDED_PROPERTY,
        "INFO.FORMATSTRINGDEFINITIONS" => k::FORMAT_STRING,
        "INFO.GROUPBYCOLUMNS" => k::GROUP_BY_COLUMN,
        "INFO.HIERARCHIES" => k::HIERARCHY,
        "INFO.KPIS" => k::KPI,
        "INFO.LEVELS" => k::LEVEL,
        "INFO.LINGUISTICMETADATA" => k::LINGUISTIC_METADATA,
        "INFO.OBJECTTRANSLATIONS" => return Some(Listed::Translations),
        "INFO.PERSPECTIVECOLUMNS" => k::PERSPECTIVE_COLUMN,
        "INFO.PERSPECTIVEHIERARCHIES" => k::PERSPECTIVE_HIERARCHY,
        "INFO.PERSPECTIVEMEASURES" => k::PERSPECTIVE_MEASURE,
        "INFO.PERSPECTIVES" => k::PERSPECTIVE,
        "INFO.PERSPECTIVETABLES" => k::PERSPECTIVE_TABLE,
        "INFO.QUERYGROUPS" => k::QUERY_GROUP,
        "INFO.REFRESHPOLICIES" => k::REFRESH_POLICY,
        "INFO.RELATEDCOLUMNDETAILS" => k::RELATED_COLUMN_DETAILS,
        "INFO.ROLEMEMBERSHIPS" => k::MEMBER,
        "INFO.ROLES" => k::ROLE,
        "INFO.TABLEPERMISSIONS" => k::TABLE_PERMISSION,
        "INFO.USERDEFINEDFUNCTIONS" => k::FUNCTION,
        "INFO.VARIATIONS" => k::VARIATION,
        _ => return None,
    }))
}

/// Whether this module evaluates the INFO function `up`.
pub(super) fn handles(up: &str) -> bool {
    listed(up).is_some()
}

/// An object of the model.
struct Node<'j> {
    kind: i64,
    id: i64,
    /// The object it belongs to, by its place among the nodes.
    owner: Option<usize>,
    json: &'j Value,
    /// The property of its owner it is under.
    under: &'static str,
}

impl<'j> Node<'j> {
    fn text(&self, key: &str) -> Option<&'j str> {
        self.json.get(key).and_then(Value::as_str)
    }

    /// The name it has, or that of the object it points at.
    fn name(&self) -> Option<&'j str> {
        self.text("name").or_else(|| self.json.as_str())
    }
}

#[derive(Default)]
struct Nodes<'j> {
    all: Vec<Node<'j>>,
    counts: HashMap<i64, i64>,
    /// Identifiers by kind, table (hierarchy) and name, lower-cased.
    ids: HashMap<(i64, String, String), i64>,
}

impl<'j> Nodes<'j> {
    fn add(&mut self, kind: i64, owner: Option<usize>, under: &'static str, json: &'j Value) {
        let n = self.counts.entry(kind).or_default();
        *n = n.saturating_add(1);
        let node = Node {
            kind,
            id: *n,
            owner,
            json,
            under,
        };
        let at = self.all.len();
        let named = match kind {
            k::QUERY_GROUP => node.text("folder"),
            _ => node.name(),
        };
        if let Some(name) = named {
            let scope = self.scope(kind, owner);
            self.ids
                .entry((kind, scope, name.to_lowercase()))
                .or_insert(node.id);
        }
        self.all.push(node);
        // (the objects of the model nest six deep at most: `children` holds no circle)
        for (key, child) in children(kind).iter().chain(ANYWHERE) {
            match json.get(key) {
                Some(Value::Array(items)) => {
                    for item in items {
                        self.add(*child, Some(at), key, item);
                    }
                }
                Some(Value::Null) | None => {}
                Some(one) => self.add(*child, Some(at), key, one),
            }
        }
    }

    /// Where the names of a kind are told apart: the table, the table and the hierarchy.
    fn scope(&self, kind: i64, owner: Option<usize>) -> String {
        let owner = owner.and_then(|o| self.all.get(o));
        match (kind, owner) {
            (k::COLUMN | k::MEASURE | k::HIERARCHY | k::PARTITION, Some(t)) => {
                t.name().unwrap_or_default().to_lowercase()
            }
            (k::LEVEL, Some(h)) => {
                let table = h.owner.and_then(|o| self.all.get(o)).and_then(Node::name);
                level_scope(table.unwrap_or_default(), h.name().unwrap_or_default())
            }
            _ => String::new(),
        }
    }

    fn id(&self, kind: i64, scope: &str, name: Option<&str>) -> V {
        let Some(name) = name else {
            return V::Blank;
        };
        match self.ids.get(&(kind, scope.to_lowercase(), name.to_lowercase())) {
            Some(id) => V::Num(*id as f64),
            None => V::Blank,
        }
    }

    /// The nearest object of `kind` that `n` belongs to.
    fn above(&self, n: &Node<'j>, kind: i64) -> Option<&Node<'j>> {
        let mut at = n.owner.and_then(|o| self.all.get(o));
        while let Some(o) = at {
            if o.kind == kind {
                return Some(o);
            }
            at = o.owner.and_then(|o| self.all.get(o));
        }
        None
    }

    fn above_id(&self, n: &Node<'j>, kind: i64) -> V {
        self.above(n, kind).map_or(V::Blank, |o| V::Num(o.id as f64))
    }

    /// The value of the column `name` for the object `n`.
    fn cell(&self, n: &Node<'j>, name: &str, ty: InfoType) -> V {
        let owner = n.owner.and_then(|o| self.all.get(o));
        let table = || self.above(n, k::TABLE).and_then(Node::name).unwrap_or_default();
        // the table a perspective or a permission is about, by its name
        let about = |kind| self.above(n, kind).and_then(Node::name).unwrap_or_default();
        // `{"table": …, "column": …}`
        let pair = |key: &str, kind: i64, part: &str| {
            let r = n.json.get(key);
            let of = |p: &str| r.and_then(|r| r.get(p)).and_then(Value::as_str);
            self.id(kind, of("table").unwrap_or_default(), of(part))
        };
        match (n.kind, name) {
            (_, "ID") => V::Num(n.id as f64),
            (_, "ModelID") => V::Num(1.0),
            // what the engine alone knows, and the secrets of a data source
            (
                _,
                "ModifiedTime"
                | "StructureModifiedTime"
                | "RefreshedTime"
                | "State"
                | "ErrorMessage"
                | "HierarchyStorageID"
                | "ConnectionString"
                | "Password"
                | "Credential",
            ) => V::Blank,
            (_, "ObjectID") => owner.map_or(V::Blank, |o| V::Num(o.id as f64)),
            (_, "ObjectType") => match (owner.map(|o| o.kind), ty) {
                (Some(k::TABLE), InfoType::Str) => V::Text("Table".into()),
                (Some(k::MEASURE), InfoType::Str) => V::Text("Measure".into()),
                (Some(code), InfoType::Int) => V::Num(code as f64),
                _ => V::Blank,
            },
            (k::PERSPECTIVE_TABLE | k::TABLE_PERMISSION, "TableID") => self.id(k::TABLE, "", n.name()),
            (_, "TableID") => self.above_id(n, k::TABLE),
            (k::PERSPECTIVE_COLUMN, "ColumnID") => self.id(k::COLUMN, about(k::PERSPECTIVE_TABLE), n.name()),
            (k::PERSPECTIVE_MEASURE, "MeasureID") => {
                self.id(k::MEASURE, about(k::PERSPECTIVE_TABLE), n.name())
            }
            (k::PERSPECTIVE_HIERARCHY, "HierarchyID") => {
                self.id(k::HIERARCHY, about(k::PERSPECTIVE_TABLE), n.name())
            }
            (k::COLUMN_PERMISSION, "ColumnID") => self.id(k::COLUMN, about(k::TABLE_PERMISSION), n.name()),
            (k::LEVEL, "ColumnID") => self.id(k::COLUMN, table(), n.text("column")),
            (k::CALENDAR_COLUMN, "ColumnID") => self.id(k::COLUMN, table(), n.name()),
            (_, "ColumnID") => self.above_id(n, k::COLUMN),
            (_, "GroupingColumnID") => self.id(k::COLUMN, table(), n.text("groupingColumn")),
            (_, "BaseColumnID") => pair("baseColumn", k::COLUMN, "column"),
            (_, "BaseTableID") => {
                let of = n.json.get("baseColumn").and_then(|c| c.get("table"));
                self.id(
                    k::TABLE,
                    "",
                    n.text("baseTable").or_else(|| of.and_then(Value::as_str)),
                )
            }
            (_, "RelationshipID") => self.id(k::RELATIONSHIP, "", n.text("relationship")),
            (_, "DefaultHierarchyID") => pair("defaultHierarchy", k::HIERARCHY, "hierarchy"),
            (_, "DefaultColumnID") => pair("defaultColumn", k::COLUMN, "column"),
            (_, "QueryGroupID") => self.id(k::QUERY_GROUP, "", n.text("queryGroup")),
            (_, "ParameterValuesColumnID") => pair("parameterValuesColumn", k::COLUMN, "name"),
            (_, "LinguisticMetadataID") => {
                let own = |c: &&Node<'j>| {
                    c.kind == k::LINGUISTIC_METADATA
                        && c.owner
                            .and_then(|o| self.all.get(o))
                            .is_some_and(|o| o.id == n.id)
                };
                self.all
                    .iter()
                    .find(own)
                    .map_or(V::Blank, |c| V::Num(c.id as f64))
            }
            (_, "IsPrimaryColumn") => V::Bool(n.under == "primaryColumn"),
            (_, "FormatStringDefinition") => n
                .json
                .get("formatStringDefinition")
                .and_then(|d| d.get("expression"))
                .map_or(V::Blank, |e| V::Text(expression_text(e))),
            (_, "CalculationGroupID") => self.above_id(n, k::CALCULATION_GROUP),
            (_, "CalendarID") => self.above_id(n, k::CALENDAR),
            (_, "CalendarColumnGroupID") => self.above_id(n, k::CALENDAR_GROUP),
            (_, "TablePermissionID") => self.above_id(n, k::TABLE_PERMISSION),
            (_, "PartitionID") => self.above_id(n, k::PARTITION),
            (_, "RelatedColumnDetailsID") => self.above_id(n, k::RELATED_COLUMN_DETAILS),
            (_, "MeasureID") => self.above_id(n, k::MEASURE),
            (_, "HierarchyID") => self.above_id(n, k::HIERARCHY),
            (_, "CultureID") => self.above_id(n, k::CULTURE),
            (_, "PerspectiveTableID") => self.above_id(n, k::PERSPECTIVE_TABLE),
            (_, "PerspectiveID") => self.above_id(n, k::PERSPECTIVE),
            (_, "RoleID") => self.above_id(n, k::ROLE),
            _ => property(n, name, ty),
        }
    }
}

fn level_scope(table: &str, hierarchy: &str) -> String {
    format!("{}\u{0}{}", table.to_lowercase(), hierarchy.to_lowercase())
}

/// A column that holds the property of its name: `DisplayFolder` is `displayFolder`.
fn property(n: &Node<'_>, name: &str, ty: InfoType) -> V {
    let mut key = String::with_capacity(name.len());
    for (i, c) in name.chars().enumerate() {
        key.push(if i == 0 { c.to_ascii_lowercase() } else { c });
    }
    let key = if key == "memberID" {
        "memberId"
    } else {
        key.as_str()
    };
    let given = n.json.get(key).filter(|v| !v.is_null());
    if let Some((names, default)) = codes(n.kind, name) {
        let given = match given {
            None => Some(default),
            Some(v) => names
                .iter()
                .find(|(x, _)| v.as_str().is_some_and(|v| v.eq_ignore_ascii_case(x)))
                .map(|(_, code)| *code)
                .or_else(|| v.as_i64()),
        };
        return given.map_or(V::Blank, |code| V::Num(code as f64));
    }
    match (ty, given) {
        (InfoType::Bool, v) => V::Bool(v.and_then(Value::as_bool).unwrap_or(false)),
        (InfoType::Int, v) => v.and_then(Value::as_i64).map_or(V::Blank, |x| V::Num(x as f64)),
        (InfoType::Time, _) => V::Blank,
        (InfoType::Str, None) => match (n.kind, name) {
            // (a page that gives a code as text: the name of the default)
            (k::DATA_SOURCE, "Type") => V::Text("Provider".into()),
            (k::DATA_SOURCE, "ImpersonationMode") => V::Text("Default".into()),
            (k::DATA_SOURCE, "Isolation") => V::Text("ReadCommitted".into()),
            _ => V::Blank,
        },
        (InfoType::Str, Some(v)) => {
            let text = expression_text(v);
            if n.kind == k::DATA_SOURCE && matches!(name, "Type" | "ImpersonationMode" | "Isolation") {
                let mut c = text.chars();
                let first = c.next().map(|x| x.to_ascii_uppercase());
                return V::Text(first.into_iter().chain(c).collect());
            }
            V::Text(text)
        }
    }
}

/// The names of the values of a property that is a code, and the code of one left out.
fn codes(of: i64, column: &str) -> Option<(&'static [(&'static str, i64)], i64)> {
    const GRANULARITY: &[(&str, i64)] = &[
        ("invalid", -1),
        ("day", 0),
        ("month", 1),
        ("quarter", 2),
        ("year", 3),
    ];
    const PERMISSION: &[(&str, i64)] = &[("default", 0), ("none", 1), ("read", 2)];
    Some(match (of, column) {
        (k::ALTERNATE_OF, "Summarization") => (
            &[("groupBy", 0), ("sum", 1), ("count", 2), ("min", 3), ("max", 4)],
            0,
        ),
        (k::CALENDAR_GROUP, "TimeUnit") => (
            &[
                ("unknown", 0),
                ("year", 1),
                ("semester", 2),
                ("semesterOfYear", 3),
                ("quarter", 4),
                ("quarterOfYear", 5),
                ("quarterOfSemester", 6),
                ("month", 7),
                ("monthOfYear", 8),
                ("monthOfSemester", 9),
                ("monthOfQuarter", 10),
                ("week", 11),
                ("weekOfYear", 12),
                ("weekOfSemester", 13),
                ("weekOfQuarter", 14),
                ("weekOfMonth", 15),
                ("date", 16),
                ("dayOfYear", 17),
                ("dayOfSemester", 18),
                ("dayOfQuarter", 19),
                ("dayOfMonth", 20),
                ("dayOfWeek", 21),
            ],
            0,
        ),
        (k::TABLE_PERMISSION | k::COLUMN_PERMISSION, "MetadataPermission") => (PERMISSION, 0),
        (k::EXTENDED_PROPERTY, "Type") => (&[("string", 0), ("json", 1)], 0),
        (k::HIERARCHY, "HideMembers") => (&[("default", 0), ("hideBlankMembers", 1)], 0),
        (k::LINGUISTIC_METADATA, "ContentType") => (&[("xml", 0), ("json", 1)], 0),
        (k::REFRESH_POLICY, "PolicyType") => (&[("basic", 0)], 0),
        (k::REFRESH_POLICY, "RollingWindowGranularity" | "IncrementalGranularity") => (GRANULARITY, -1),
        (k::REFRESH_POLICY, "Mode") => (&[("import", 0), ("hybrid", 1)], 0),
        (k::MEMBER, "MemberType") => (&[("auto", 1), ("user", 2), ("group", 3)], 1),
        (k::ROLE, "ModelPermission") => (
            &[
                ("none", 1),
                ("read", 2),
                ("readRefresh", 3),
                ("refresh", 4),
                ("administrator", 5),
            ],
            1,
        ),
        (k::EXPRESSION, "Kind") => (&[("m", 0)], 0),
        _ => return None,
    })
}

/// The translations of one object and of those in it, under the culture `culture`.
fn translated(nodes: &Nodes<'_>, culture: i64, of: i64, scope: &str, json: &Value, out: &mut Vec<Vec<V>>) {
    let name = json.get("name").and_then(Value::as_str).unwrap_or_default();
    let id = match of {
        k::MODEL => V::Num(1.0),
        _ => nodes.id(of, scope, Some(name)),
    };
    for (key, property) in [
        ("translatedCaption", "Caption"),
        ("translatedDescription", "Description"),
        ("translatedDisplayFolder", "DisplayFolder"),
    ] {
        if let Some(value) = json.get(key).filter(|v| !v.is_null()) {
            out.push(vec![
                V::Num(out.len().saturating_add(1) as f64),
                V::Num(culture as f64),
                id.clone(),
                V::Num(of as f64),
                V::Text(property.into()),
                V::Text(expression_text(value)),
                V::Blank,
            ]);
        }
    }
    let inside: &[(&str, i64)] = match of {
        k::MODEL => &[
            ("tables", k::TABLE),
            ("perspectives", k::PERSPECTIVE),
            ("roles", k::ROLE),
            ("expressions", k::EXPRESSION),
        ],
        k::TABLE => &[
            ("columns", k::COLUMN),
            ("measures", k::MEASURE),
            ("hierarchies", k::HIERARCHY),
        ],
        k::HIERARCHY => &[("levels", k::LEVEL)],
        _ => &[],
    };
    let scope = match of {
        k::TABLE => name.to_lowercase(),
        k::HIERARCHY => level_scope(scope, name),
        _ => String::new(),
    };
    for (key, child) in inside {
        for x in json.get(key).and_then(Value::as_array).into_iter().flatten() {
            translated(nodes, culture, *child, &scope, x, out);
        }
    }
}

/// The rows of an INFO function of [`handles`], in the order of [`info_columns`].
pub(super) fn rows(up: &str, m: &SemanticModel) -> Vec<Vec<V>> {
    let doc = bicraft_tmsl::to_value(m);
    let Some(model) = doc.get("model") else {
        return Vec::new();
    };
    let mut nodes = Nodes::default();
    nodes.add(k::MODEL, None, "", model);
    match listed(up) {
        Some(Listed::Objects(of)) => {
            let cols = info_columns(up).unwrap_or_default();
            nodes
                .all
                .iter()
                .filter(|n| n.kind == of)
                .map(|n| cols.iter().map(|(name, ty)| nodes.cell(n, name, *ty)).collect())
                .collect()
        }
        Some(Listed::Translations) => {
            let mut out = Vec::new();
            for c in nodes.all.iter().filter(|n| n.kind == k::CULTURE) {
                if let Some(t) = c.json.get("translations").and_then(|t| t.get("model")) {
                    translated(&nodes, c.id, k::MODEL, "", t, &mut out);
                }
            }
            out
        }
        None => Vec::new(),
    }
}
