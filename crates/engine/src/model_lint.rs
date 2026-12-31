//! BIcraft's model, Power Query and report-layout rules of `model.analyze` (G209): what a model
//! or report opened from a file can hold although the editing commands refuse to make it.
//!
//! - Model: two active relationships between the same tables; a filter path made ambiguous by
//!   active relationships (the check `relationship.add` makes, [`ambiguous_pairs`]); relationship
//!   key columns of different data types; a column sorted by itself or by a cycle of sort-by
//!   columns; a sort-by column with more than one value for one value of the column it sorts, in
//!   the session's data (the check `column.set` makes); a measure with both a static and a dynamic
//!   format string; a visible measure in a hidden table; and, over the data (`crate::model_data`),
//!   keys that repeat, relationships that match nothing, texts DAX looks for in vain; and a
//!   calculated table or column that shows a role the rows it filters elsewhere (`crate::model_lint_roles`).
//! - Power Query: a query naming a step, query or parameter that does not exist (the
//!   `m-undefined-name` diagnostics of `model.validate`).
//! - Report: two pages with one name or one display name, two visuals with one name on a page, a
//!   visual sticking out of its page, a visual of zero size (the structure checks of
//!   `report.validate`).
//!
//! Each finding has the shape of the report rules' (`crate::report_lint`): `rule_id`, severity,
//! `object`, `location`, `message`, `suggestion` and, when one command repairs it, `fix`.
//! Role: validate model relationship m-expression report

use std::collections::{HashMap, HashSet};

use bicraft_dax::ModelIndex;
use bicraft_model::{DataType, SemanticModel};
use bicraft_report::Report;
use bicraft_vertipaq::CellValue;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::edit::{dax_column, dax_measure, dax_table};
use crate::relationship_set::ambiguous_pairs;

/// The `source` of these rules in `model.analyze`'s rule list.
pub(crate) const SOURCE: &str = "bicraft model rules";
/// Categories: the model, its Power Query queries, the report's pages and visuals.
pub(crate) const MODEL: &str = "Model checks";
pub(crate) const POWER_QUERY: &str = "Power Query";
pub(crate) const LAYOUT: &str = "Report layout";

/// Most rows of a column read for the sort-by check; a longer column is not checked (the rule is
/// then `partial`).
const MAX_SORT_ROWS: usize = 1_000_000;
/// Values listed in one sort-by finding.
const MAX_LISTED: usize = 5;
/// Relationships tried as the one to make inactive for an ambiguous path.
const MAX_FIX_TRIES: usize = 200;

/// One rule: id, name, severity level (1 info, 2 warning, 3 error) and category.
pub(crate) struct LintRule {
    pub id: &'static str,
    pub name: &'static str,
    pub severity: u8,
    pub category: &'static str,
}

pub(crate) const DUPLICATE_ACTIVE: &str = "MODEL_DUPLICATE_ACTIVE_RELATIONSHIP";
pub(crate) const AMBIGUOUS_PATH: &str = "MODEL_AMBIGUOUS_FILTER_PATH";
pub(crate) const KEY_TYPES: &str = "MODEL_RELATIONSHIP_KEY_TYPES";
pub(crate) const SORT_BY_CYCLE: &str = "MODEL_SORT_BY_CYCLE";
pub(crate) const SORT_BY_VALUES: &str = "MODEL_SORT_BY_SEVERAL_VALUES";
pub(crate) const BOTH_FORMATS: &str = "MODEL_STATIC_AND_DYNAMIC_FORMAT";
pub(crate) const HIDDEN_TABLE_MEASURE: &str = "MODEL_VISIBLE_MEASURE_IN_HIDDEN_TABLE";
pub(crate) const ONE_SIDE: &str = "MODEL_RELATIONSHIP_ONE_SIDE_REPEATS";
pub(crate) const NO_MATCH: &str = "MODEL_RELATIONSHIP_WITHOUT_MATCH";
pub(crate) const VALUE_NOT_IN_DATA: &str = "MODEL_DAX_VALUE_NOT_IN_DATA";
pub(crate) const SHOWN_TO_ROLES: &str = "MODEL_CALCULATED_DATA_SHOWN_TO_ROLES";
pub(crate) const M_UNDEFINED: &str = "M_UNDEFINED_NAME";
pub(crate) const DUPLICATE_PAGE: &str = "REPORT_DUPLICATE_PAGE_NAME";
pub(crate) const DUPLICATE_VISUAL: &str = "REPORT_DUPLICATE_VISUAL_NAME";
pub(crate) const OFF_PAGE: &str = "REPORT_VISUAL_OFF_PAGE";
pub(crate) const NO_SIZE: &str = "REPORT_VISUAL_NO_SIZE";

/// The rules, in the order findings are listed.
pub(crate) const RULES: &[LintRule] = &[
    LintRule {
        id: DUPLICATE_ACTIVE,
        name: "Two active relationships between the same tables",
        severity: 3,
        category: MODEL,
    },
    LintRule {
        id: AMBIGUOUS_PATH,
        name: "A filter reaches a table by two paths of active relationships",
        severity: 3,
        category: MODEL,
    },
    LintRule {
        id: KEY_TYPES,
        name: "A relationship's key columns have different data types",
        severity: 2,
        category: MODEL,
    },
    LintRule {
        id: SORT_BY_CYCLE,
        name: "A column is sorted by itself or by a cycle of sort-by columns",
        severity: 3,
        category: MODEL,
    },
    LintRule {
        id: SORT_BY_VALUES,
        name: "A sort-by column has more than one value for one value of the column it sorts",
        severity: 3,
        category: MODEL,
    },
    LintRule {
        id: BOTH_FORMATS,
        name: "A measure has both a static and a dynamic format string",
        severity: 3,
        category: MODEL,
    },
    LintRule {
        id: HIDDEN_TABLE_MEASURE,
        name: "A visible measure is in a hidden table",
        severity: 2,
        category: MODEL,
    },
    LintRule {
        id: ONE_SIDE,
        name: "The one side of a relationship has a value twice or a blank",
        severity: 3,
        category: MODEL,
    },
    LintRule {
        id: NO_MATCH,
        name: "The two columns of a relationship have no value in common",
        severity: 2,
        category: MODEL,
    },
    LintRule {
        id: VALUE_NOT_IN_DATA,
        name: "DAX compares a column with a text it does not hold",
        severity: 2,
        category: MODEL,
    },
    LintRule {
        id: SHOWN_TO_ROLES,
        name: "A calculated table or column shows a role what it filters elsewhere",
        severity: 2,
        category: MODEL,
    },
    LintRule {
        id: M_UNDEFINED,
        name: "A query names a step, query or parameter that does not exist",
        severity: 3,
        category: POWER_QUERY,
    },
    LintRule {
        id: DUPLICATE_PAGE,
        name: "Two pages have the same name or display name",
        severity: 3,
        category: LAYOUT,
    },
    LintRule {
        id: DUPLICATE_VISUAL,
        name: "Two visuals of a page have the same name",
        severity: 3,
        category: LAYOUT,
    },
    LintRule {
        id: OFF_PAGE,
        name: "A visual lies outside its page",
        severity: 2,
        category: LAYOUT,
    },
    LintRule {
        id: NO_SIZE,
        name: "A visual has no size",
        severity: 2,
        category: LAYOUT,
    },
];

/// What the rules found: the findings, and the rules that ran only in part, with the reason.
#[derive(Default)]
pub(crate) struct Lint {
    pub findings: Vec<Value>,
    pub partial: Vec<(&'static str, String)>,
}

/// Where a finding is and what it says.
pub(crate) struct At {
    pub object_type: &'static str,
    pub object: String,
    pub table: Option<String>,
    pub location: Map<String, Value>,
    pub message: String,
    pub suggestion: Option<String>,
    pub fix: Option<Value>,
}

impl Lint {
    pub(crate) fn push(&mut self, rule_id: &str, at: At) {
        let Some(r) = RULES.iter().find(|r| r.id == rule_id) else {
            return;
        };
        let mut o = Map::new();
        o.insert("rule_id".into(), json!(r.id));
        o.insert("rule_name".into(), json!(r.name));
        o.insert("category".into(), json!(r.category));
        o.insert("severity".into(), json!(bicraft_bpa::severity_name(r.severity)));
        o.insert("severity_level".into(), json!(r.severity));
        o.insert("object_type".into(), json!(at.object_type));
        o.insert("object".into(), json!(at.object));
        if let Some(t) = at.table {
            o.insert("table".into(), json!(t));
        }
        o.insert("location".into(), Value::Object(at.location));
        o.insert("message".into(), json!(at.message));
        if let Some(s) = at.suggestion {
            o.insert("suggestion".into(), json!(s));
        }
        if let Some(f) = at.fix {
            o.insert("fix".into(), f);
        }
        self.findings.push(Value::Object(o));
    }
}

pub(crate) fn loc(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect()
}

/// The unordered pair of lower-cased table names a relationship links.
fn pair(a: &str, b: &str) -> (String, String) {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    if a <= b { (a, b) } else { (b, a) }
}

/// A table's name as the model spells it, from a lower-cased one.
fn table_name(m: &SemanticModel, lower: &str) -> String {
    m.table(lower)
        .map_or_else(|| lower.to_string(), |t| t.name.clone())
}

/// Two active relationships between one pair of tables, then filter paths made ambiguous by the
/// active relationships left once those are set aside.
fn relationships(m: &SemanticModel, out: &mut Lint) {
    let mut first: HashMap<(String, String), &str> = HashMap::new();
    let mut kept = Vec::new();
    for r in &m.relationships {
        if !r.is_active || r.from_table.eq_ignore_ascii_case(&r.to_table) {
            kept.push(r.clone());
            continue;
        }
        let key = pair(&r.from_table, &r.to_table);
        match first.get(&key) {
            None => {
                first.insert(key, &r.name);
                kept.push(r.clone());
            }
            Some(other) => {
                let (f, t) = (
                    dax_column(&r.from_table, &r.from_column),
                    dax_column(&r.to_table, &r.to_column),
                );
                out.push(
                    DUPLICATE_ACTIVE,
                    At {
                        object_type: "Relationship",
                        object: r.name.clone(),
                        table: Some(r.from_table.clone()),
                        location: loc(&[
                            ("relationship", json!(r.name)),
                            ("from", json!(f)),
                            ("to", json!(t)),
                            ("other", json!(other)),
                        ]),
                        message: format!(
                            "relationship `{}` ({f} to {t}) is active, and so is `{other}` between the same \
                             tables: a model has one active relationship between two tables",
                            r.name
                        ),
                        suggestion: None,
                        fix: Some(json!({"command": "relationship.set",
                                         "params": {"name": r.name, "active": false}})),
                    },
                );
                let mut r = r.clone();
                r.is_active = false;
                kept.push(r);
            }
        }
    }
    let scratch = SemanticModel {
        relationships: kept,
        ..SemanticModel::default()
    };
    let Some(pairs) = ambiguous_pairs(&scratch) else {
        out.partial.push((
            AMBIGUOUS_PATH,
            "the model has too many filter paths to search them all".into(),
        ));
        return;
    };
    if pairs.is_empty() {
        return;
    }
    // for each active relationship, the ambiguous pairs that making it inactive removes
    let mut cures: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let active: Vec<usize> = (0..scratch.relationships.len())
        .rev()
        .filter(|&i| scratch.relationships.get(i).is_some_and(|r| r.is_active))
        .take(MAX_FIX_TRIES)
        .collect();
    for i in active {
        let mut trial = SemanticModel {
            relationships: scratch.relationships.clone(),
            ..SemanticModel::default()
        };
        let Some(r) = trial.relationships.get_mut(i) else {
            continue;
        };
        r.is_active = false;
        let name = r.name.clone();
        if let Some(after) = ambiguous_pairs(&trial) {
            let gone: Vec<(String, String)> = pairs.iter().filter(|p| !after.contains(p)).cloned().collect();
            if !gone.is_empty() {
                cures.push((name, gone));
            }
        }
    }
    for (from, to) in &pairs {
        let (f, t) = (table_name(m, from), table_name(m, to));
        let cure = cures
            .iter()
            .find(|(_, gone)| gone.iter().any(|(a, b)| a == from && b == to))
            .map(|(n, _)| n.clone());
        let mut message = format!(
            "a filter on {} reaches {} by two different paths of active relationships, so the result \
             depends on the path taken",
            dax_table(&f),
            dax_table(&t)
        );
        if let Some(n) = &cure {
            message.push_str(&format!("; making relationship `{n}` inactive leaves one path"));
        }
        let mut location = loc(&[("from_table", json!(f)), ("to_table", json!(t))]);
        if let Some(n) = &cure {
            location.insert("relationship".into(), json!(n));
        }
        out.push(
            AMBIGUOUS_PATH,
            At {
                object_type: "Relationship",
                object: format!("{} to {}", dax_table(&f), dax_table(&t)),
                table: Some(f.clone()),
                location,
                message,
                suggestion: cure.clone(),
                fix: cure
                    .map(|n| json!({"command": "relationship.set", "params": {"name": n, "active": false}})),
            },
        );
    }
}

/// Relationships whose two columns have different (known) data types.
fn key_types(m: &SemanticModel, out: &mut Lint) {
    let ix = ModelIndex::new(m);
    let dtype = |t: &str, c: &str| ix.column(t, c).map_or(DataType::Unknown, |(_, c)| c.data_type);
    for r in &m.relationships {
        let (a, b) = (
            dtype(&r.from_table, &r.from_column),
            dtype(&r.to_table, &r.to_column),
        );
        if a == b || a == DataType::Unknown || b == DataType::Unknown {
            continue;
        }
        let (f, t) = (
            dax_column(&r.from_table, &r.from_column),
            dax_column(&r.to_table, &r.to_column),
        );
        let (an, bn) = (a.as_tmsl().unwrap_or("unknown"), b.as_tmsl().unwrap_or("unknown"));
        out.push(
            KEY_TYPES,
            At {
                object_type: "Relationship",
                object: r.name.clone(),
                table: Some(r.from_table.clone()),
                location: loc(&[
                    ("relationship", json!(r.name)),
                    ("from", json!(f)),
                    ("to", json!(t)),
                ]),
                message: format!(
                    "relationship `{}` links {f} ({an}) to {t} ({bn}): values of different types match \
                     only through a conversion; give both columns one data type",
                    r.name
                ),
                suggestion: None,
                fix: None,
            },
        );
    }
}

/// Columns sorted by themselves, and cycles of sort-by columns (reported once, at the cycle's
/// first column in table order).
fn sort_by_cycles(m: &SemanticModel, out: &mut Lint) -> HashSet<(String, String)> {
    let mut in_cycle = HashSet::new();
    for t in &m.tables {
        let index: HashMap<String, usize> = t
            .columns
            .iter()
            .enumerate()
            .map(|(i, c)| (c.name.to_lowercase(), i))
            .collect();
        let next = |i: usize| {
            t.columns
                .get(i)
                .and_then(|c| c.sort_by_column.as_deref())
                .and_then(|s| index.get(&s.to_lowercase()).copied())
        };
        for (i, c) in t.columns.iter().enumerate() {
            let Some(target) = c.sort_by_column.as_deref() else {
                continue;
            };
            // walk the chain; a cycle through `i` comes back to it within the column count
            let mut chain = vec![i];
            let mut at = next(i);
            let mut back = false;
            while let Some(j) = at {
                if j == i {
                    back = true;
                    break;
                }
                if chain.contains(&j) || chain.len() > t.columns.len() {
                    break;
                }
                chain.push(j);
                at = next(j);
            }
            if !back {
                continue;
            }
            in_cycle.insert((t.name.to_lowercase(), c.name.to_lowercase()));
            // reported at the cycle's first column only
            if chain.iter().any(|&j| j < i) {
                continue;
            }
            let me = dax_column(&t.name, &c.name);
            let message = if chain.len() == 1 {
                format!("{me} is sorted by itself")
            } else {
                let names: Vec<String> = chain
                    .iter()
                    .chain(std::iter::once(&i))
                    .filter_map(|&j| t.columns.get(j))
                    .map(|x| dax_measure(&x.name))
                    .collect();
                format!(
                    "{me} is sorted by {}, and the sort-by columns come back to it: {}",
                    dax_column(&t.name, target),
                    names.join(" → ")
                )
            };
            out.push(
                SORT_BY_CYCLE,
                At {
                    object_type: "Column",
                    object: me,
                    table: Some(t.name.clone()),
                    location: loc(&[("table", json!(t.name)), ("column", json!(c.name))]),
                    message: format!("{message}; a column's sort order cannot depend on itself"),
                    suggestion: None,
                    fix: Some(json!({"command": "column.set",
                                     "params": {"table": t.name, "name": c.name, "sort_by_column": null}})),
                },
            );
        }
    }
    in_cycle
}

/// Sort-by columns with more than one value for one value of the column they sort, read from the
/// session's data (columns without data are not checked).
fn sort_by_values(s: &Session, m: &SemanticModel, skip: &HashSet<(String, String)>, out: &mut Lint) {
    let read = |t: &str, c: &str| match crate::preview::read_from_source(s, t) {
        true => Err("DirectQuery: its rows are at its source".to_string()),
        false => crate::preview::column_values(s, t, c, MAX_SORT_ROWS),
    };
    let mut unread = Vec::new();
    for t in &m.tables {
        for c in &t.columns {
            let Some(target) = c.sort_by_column.as_deref() else {
                continue;
            };
            let Some(b) = t.column(target) else {
                continue;
            };
            if skip.contains(&(t.name.to_lowercase(), c.name.to_lowercase()))
                || b.name.eq_ignore_ascii_case(&c.name)
            {
                continue;
            }
            let (va, vb): (Vec<CellValue>, Vec<CellValue>) =
                match (read(&t.name, &c.name), read(&t.name, &b.name)) {
                    (Ok(Some(a)), Ok(Some(b))) if a.len() == b.len() => (a, b),
                    (Ok(None), _) | (_, Ok(None)) => continue,
                    (Err(e), _) | (_, Err(e)) => {
                        unread.push(format!("{}: {e}", dax_column(&t.name, &c.name)));
                        continue;
                    }
                    _ => {
                        unread.push(format!(
                            "{}: its data differ in length",
                            dax_column(&t.name, &c.name)
                        ));
                        continue;
                    }
                };
            let mut conflicts =
                crate::model_props::sort_conflicts(&va, &vb, &crate::datasrc::member_keys(s.model.as_ref()));
            if conflicts.is_empty() {
                continue;
            }
            conflicts.truncate(MAX_LISTED);
            let (me, by) = (dax_column(&t.name, &c.name), dax_column(&t.name, &b.name));
            out.push(
                SORT_BY_VALUES,
                At {
                    object_type: "Column",
                    object: me.clone(),
                    table: Some(t.name.clone()),
                    location: loc(&[
                        ("table", json!(t.name)),
                        ("column", json!(c.name)),
                        ("sort_by_column", json!(b.name)),
                    ]),
                    message: format!(
                        "{me} is sorted by {by}, which has more than one value for the same {me} value in \
                         the data: {}; a column is sorted by another only when each of its values has one \
                         sort value (column.set refuses this sort-by column for that reason)",
                        conflicts.join("; ")
                    ),
                    suggestion: None,
                    fix: Some(json!({"command": "column.set",
                                     "params": {"table": t.name, "name": c.name, "sort_by_column": null}})),
                },
            );
        }
    }
    if !unread.is_empty() {
        out.partial.push((
            SORT_BY_VALUES,
            format!("some columns were not read: {}", unread.join("; ")),
        ));
    }
}

/// Measures with both format strings, and visible measures of hidden tables.
fn measures(m: &SemanticModel, out: &mut Lint) {
    for t in &m.tables {
        for x in &t.measures {
            let me = dax_measure(&x.name);
            let location = || loc(&[("table", json!(t.name)), ("measure", json!(x.name))]);
            let dynamic = x
                .extra
                .get(crate::model_props::FORMAT_STRING_DEFINITION)
                .map(|d| d.get("expression").and_then(Value::as_str));
            if let (Some(st), Some(dynamic)) = (&x.format_string, dynamic) {
                out.push(
                    BOTH_FORMATS,
                    At {
                        object_type: "Measure",
                        object: me.clone(),
                        table: Some(t.name.clone()),
                        location: location(),
                        message: format!(
                            "measure {me} has the static format string `{st}` and a dynamic format string: \
                             a measure has one or the other; setting the dynamic one again clears the static one"
                        ),
                        suggestion: None,
                        fix: dynamic.map(|e| {
                            json!({"command": "measure.set",
                                   "params": {"name": x.name, "table": t.name, "format_string_definition": e}})
                        }),
                    },
                );
            }
            if t.is_hidden && !x.is_hidden {
                out.push(
                    HIDDEN_TABLE_MEASURE,
                    At {
                        object_type: "Measure",
                        object: me.clone(),
                        table: Some(t.name.clone()),
                        location: location(),
                        message: format!(
                            "measure {me} is not hidden, but its table {} is: the measure is hidden with its \
                             table; move it to a visible table, show the table, or hide the measure too",
                            dax_table(&t.name)
                        ),
                        suggestion: None,
                        fix: None,
                    },
                );
            }
        }
    }
}

/// M queries naming a step, query or parameter that does not exist, with a near name (a step of
/// the same query, or a query of the model).
fn undefined_names(m: &SemanticModel, out: &mut Lint) {
    let (_, _, objects) = crate::mquery::model_m_validation(m);
    let queries = crate::mquery::query_names(m);
    for o in &objects {
        let name = o.get("name").and_then(Value::as_str).unwrap_or_default();
        let table = o.get("table").and_then(Value::as_str);
        let kind = o.get("kind").and_then(Value::as_str).unwrap_or_default();
        let expression = match table {
            Some(t) => m
                .table(t)
                .and_then(|t| t.partitions.iter().find(|p| p.name == name))
                .and_then(|p| p.expression.clone()),
            None => m
                .expressions
                .iter()
                .find(|e| e.name == name)
                .map(|e| e.expression.clone()),
        };
        let steps = expression
            .map(|e| {
                bicraft_data::m::analyze_all(vec![e], &bicraft_data::Limits::default())
                    .into_iter()
                    .next()
                    .unwrap_or_default()
                    .steps
            })
            .unwrap_or_default();
        let query = table.unwrap_or(name);
        for d in o
            .get("diagnostics")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if d.get("code").and_then(Value::as_str) != Some("m-undefined-name") {
                continue;
            }
            let Some(missing) = d.get("name").and_then(Value::as_str) else {
                continue;
            };
            let candidates = steps
                .iter()
                .map(String::as_str)
                .chain(queries.iter().map(String::as_str));
            let suggestion = crate::report_lint::near(missing, candidates).map(str::to_string);
            let mut location = loc(&[("query", json!(query)), ("name", json!(missing))]);
            if let Some(t) = table {
                location.insert("table".into(), json!(t));
                location.insert("partition".into(), json!(name));
            }
            for k in ["line", "column"] {
                if let Some(v) = d.get(k) {
                    location.insert(k.into(), v.clone());
                }
            }
            let mut message = format!(
                "query `{query}` names `{missing}`, which is not one of its steps, a query or a parameter \
                 of the model, nor a library function"
            );
            if let Some(s) = &suggestion {
                message.push_str(&format!("; did you mean `{s}`?"));
            }
            out.push(
                M_UNDEFINED,
                At {
                    object_type: if kind == "partition" {
                        "Partition"
                    } else {
                        "Expression"
                    },
                    object: query.to_string(),
                    table: table.map(str::to_string),
                    location,
                    message,
                    suggestion,
                    fix: None,
                },
            );
        }
    }
}

/// A page's display name, or its name when it has none.
fn display(page: &bicraft_report::Page) -> &str {
    if page.display_name.is_empty() {
        &page.name
    } else {
        &page.display_name
    }
}

/// A display name for `base` none of `taken` has: `base (2)`, `base (3)`, …
fn free_name(base: &str, taken: &[&str]) -> String {
    (2..=10_000u32)
        .map(|n| format!("{base} ({n})"))
        .find(|c| !taken.iter().any(|t| t.eq_ignore_ascii_case(c)))
        .unwrap_or_else(|| base.to_string())
}

/// Duplicate page and visual names, visuals off their page or without a size.
fn layout(r: &Report, out: &mut Lint) {
    let mut names: HashSet<String> = HashSet::new();
    let mut displays: HashSet<String> = HashSet::new();
    let taken: Vec<&str> = r.pages.iter().map(|p| p.display_name.as_str()).collect();
    let mut renamed: Vec<String> = Vec::new();
    for page in &r.pages {
        let shown = display(page);
        let page_loc = || loc(&[("page", json!(shown)), ("page_name", json!(page.name))]);
        let name_free = r
            .pages
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case(&page.name))
            .count()
            == 1;
        if !names.insert(page.name.to_lowercase()) {
            out.push(
                DUPLICATE_PAGE,
                At {
                    object_type: "Page",
                    object: page.name.clone(),
                    table: None,
                    location: page_loc(),
                    message: format!(
                        "page \"{shown}\" has the name `{}`, which another page has: each page needs a name \
                         of its own",
                        page.name
                    ),
                    suggestion: None,
                    fix: None,
                },
            );
        } else if !page.display_name.is_empty() && !displays.insert(page.display_name.to_lowercase()) {
            let mut all: Vec<&str> = taken.clone();
            all.extend(renamed.iter().map(String::as_str));
            let new = free_name(&page.display_name, &all);
            renamed.push(new.clone());
            out.push(
                DUPLICATE_PAGE,
                At {
                    object_type: "Page",
                    object: page.display_name.clone(),
                    table: None,
                    location: page_loc(),
                    message: format!(
                        "page `{}` has the display name \"{shown}\", which another page has: a page named by \
                         its display name (drillthrough, navigation, commands) is ambiguous",
                        page.name
                    ),
                    suggestion: Some(new.clone()),
                    fix: name_free.then(|| {
                        json!({"command": "page.rename", "params": {"page": page.name, "display_name": new}})
                    }),
                },
            );
        }
        let mut visuals: HashSet<String> = HashSet::new();
        for v in &page.visuals {
            let vloc = || crate::report_lint::visual_loc(page, v);
            if !visuals.insert(v.name.to_lowercase()) {
                out.push(
                    DUPLICATE_VISUAL,
                    At {
                        object_type: "Visual",
                        object: v.name.clone(),
                        table: None,
                        location: vloc(),
                        message: format!(
                            "page \"{shown}\" has two visuals named `{}`: each visual of a page needs a name of \
                             its own",
                            v.name
                        ),
                        suggestion: None,
                        fix: None,
                    },
                );
            }
            let pos = &v.position;
            if !(pos.width > 0.0 && pos.height > 0.0) {
                out.push(
                    NO_SIZE,
                    At {
                        object_type: "Visual",
                        object: v.name.clone(),
                        table: None,
                        location: vloc(),
                        message: format!(
                            "page \"{shown}\", visual `{}` is {} x {} px: it cannot be seen or selected on the \
                             canvas",
                            v.name, pos.width, pos.height
                        ),
                        suggestion: None,
                        fix: None,
                    },
                );
                continue;
            }
            // a grouped visual's position is its group's business
            if v.parent_group.is_some() {
                continue;
            }
            let Some(why) = crate::report::outside_page_warning(page, pos) else {
                continue;
            };
            // moved (and shrunk when larger than the page) to lie inside it
            let (w, h) = (pos.width.min(page.width), pos.height.min(page.height));
            let (x, y) = (
                pos.x.clamp(0.0, (page.width - w).max(0.0)),
                pos.y.clamp(0.0, (page.height - h).max(0.0)),
            );
            let mut params = json!({"page": page.name, "visual": v.name, "x": x, "y": y});
            if w < pos.width {
                params["width"] = json!(w);
            }
            if h < pos.height {
                params["height"] = json!(h);
            }
            let fix = (page.width > 0.0 && page.height > 0.0)
                .then(|| json!({"command": "visual.set_position", "params": params}));
            out.push(
                OFF_PAGE,
                At {
                    object_type: "Visual",
                    object: v.name.clone(),
                    table: None,
                    location: vloc(),
                    message: format!("page \"{shown}\", visual `{}`: {why}", v.name),
                    suggestion: None,
                    fix,
                },
            );
        }
    }
}

/// The model and Power Query rules over the open model.
pub(crate) fn model_findings(s: &Session, m: &SemanticModel) -> Lint {
    let mut out = Lint::default();
    relationships(m, &mut out);
    crate::model_lint_roles::shown_to_roles(m, &mut out);
    key_types(m, &mut out);
    let cycles = sort_by_cycles(m, &mut out);
    sort_by_values(s, m, &cycles, &mut out);
    measures(m, &mut out);
    crate::model_data::findings(s, m, &mut out);
    undefined_names(m, &mut out);
    sort(&mut out);
    out
}

/// The report-layout rules over the open report.
pub(crate) fn report_findings(r: &Report) -> Lint {
    let mut out = Lint::default();
    layout(r, &mut out);
    sort(&mut out);
    out
}

fn sort(out: &mut Lint) {
    let order = |f: &Value| {
        let id = f.get("rule_id").and_then(Value::as_str).unwrap_or_default();
        RULES.iter().position(|r| r.id == id).unwrap_or(RULES.len())
    };
    out.findings.sort_by_key(order);
}
