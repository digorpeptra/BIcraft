//! `model.lineage` (G123): where a visual's field, a measure or a column comes from, as a tree
//! back to the data source (docs/mcp.md "Column lineage").
//!
//! Role: find column measure visual connector
//!
//! - **DAX**: a measure, a calculated column or a calculated table reads the objects its
//!   expression references, resolved as renames and removals resolve them
//!   ([`Renamer::references_as_used`]); each is followed in turn. A `RELATED`, `RELATEDTABLE`,
//!   `USERELATIONSHIP` or `CROSSFILTER` call adds the relationships it crosses (for `RELATED`,
//!   the shortest path of active relationships from the expression's tables to the column's).
//! - **M**: a column of a table loaded by Power Query is followed through its query's applied
//!   steps (`bicraft_data::m::lineage`): renames, type changes, added columns (and the columns
//!   their formula reads), expanded merges into the merged query, references to other queries,
//!   up to the step that reads the source (the file, database or other source calls of that
//!   step, as `query.dependencies` labels them). A step the walk cannot follow ends the branch
//!   with the reason.
//!
//! Nothing is evaluated. The tree is bounded: each object is expanded once (a second meeting is
//! marked `repeated`), an object met again on its own path is marked `cycle`, and the depth and
//! the number of nodes are capped (`truncated`).

use std::collections::{HashSet, VecDeque};

use bicraft_data::Limits;
use bicraft_data::m::lineage::{Origin, trace};
use bicraft_dax::deps::ObjectRef;
use bicraft_dax::rename::{Renamer, Site};
use bicraft_dax::{TokenKind, tokenize};
use bicraft_model::{Relationship, SemanticModel};
use bicraft_report::FieldRef;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::edit::{dax_column, dax_measure};
use crate::mquery::is_m;
use crate::params::{allow, opt_str};
use crate::refs::{field_text, parse_field, resolve_field};
use crate::report::binding_matches;

/// Default and largest depth of the tree.
const DEFAULT_DEPTH: usize = 32;
const MAX_DEPTH_PARAM: usize = 64;
/// Most nodes in one answer.
const MAX_NODES: usize = 2_000;
/// Longest expression text in a node, in characters.
const MAX_TEXT: usize = 2_000;
/// Longest relationship path followed for `RELATED`.
const MAX_PATH: usize = 8;
/// DAX functions that cross a relationship.
const REL_FUNCTIONS: [&str; 4] = ["RELATED", "RELATEDTABLE", "USERELATIONSHIP", "CROSSFILTER"];

/// `model.lineage`; see the module docs.
pub(crate) fn model_lineage(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["field", "page", "visual", "table", "column", "measure", "depth"],
    )?;
    let m = s.model.as_ref().ok_or("no model is open (file.open first)")?;
    let depth = match p.get("depth") {
        None | Some(Value::Null) => DEFAULT_DEPTH,
        Some(v) => v
            .as_u64()
            .and_then(|d| usize::try_from(d).ok())
            .filter(|d| (1..=MAX_DEPTH_PARAM).contains(d))
            .ok_or_else(|| format!("`depth` must be a whole number from 1 to {MAX_DEPTH_PARAM}"))?,
    };
    let field = opt_str(p, "field")?;
    let mut b = Builder::new(m, depth);
    let tree = if let Some(visual) = opt_str(p, "visual")? {
        let r = s.report.as_ref().ok_or("no report is open")?;
        let (page, v) = crate::interact::find_visual(r, p)?;
        let parsed = field.map(parse_field).transpose()?;
        let mut children = Vec::new();
        let mut skipped = Vec::new();
        for f in &v.fields {
            if parsed.as_ref().is_some_and(|x| !binding_matches(&f.field, x)) {
                continue;
            }
            let text = field_text(&f.field);
            match object_of(&f.field) {
                Some(obj) => {
                    let child = b.node(&obj, 1);
                    children.push(json!({"kind": "field", "role": f.role, "field": text,
                        "children": [child]}));
                }
                None => skipped.push(json!({"role": f.role, "field": text})),
            }
        }
        if let (Some(f), true) = (field, children.is_empty()) {
            return Err(format!("{f} is not bound to visual `{visual}`"));
        }
        json!({"kind": "visual", "page": page.display_name, "visual": v.name,
            "children": children, "skipped": skipped})
    } else {
        let obj = target(m, p, field)?;
        b.node(&obj, 0)
    };
    Ok(json!({
        "tree": tree,
        "nodes": b.count,
        "truncated": b.truncated,
        "depth": depth,
    }))
}

/// The object a visual's field reads (`None` for a hierarchy level or an expression).
fn object_of(f: &FieldRef) -> Option<ObjectRef> {
    match f {
        FieldRef::Column { table, column } | FieldRef::Aggregation { table, column, .. } => {
            Some(ObjectRef::Column {
                table: table.clone(),
                name: column.clone(),
            })
        }
        FieldRef::Measure { table, measure } => Some(ObjectRef::Measure {
            table: table.clone(),
            name: measure.clone(),
        }),
        FieldRef::Other { .. } => None,
    }
}

/// The object `field`, `measure` or `table` + `column` names.
fn target(m: &SemanticModel, p: &Value, field: Option<&str>) -> Result<ObjectRef, String> {
    if let Some(f) = field {
        return object_of(&resolve_field(Some(m), f)?.field)
            .ok_or_else(|| format!("{f} is not a column or a measure"));
    }
    if let Some(name) = opt_str(p, "measure")? {
        let found = match opt_str(p, "table")? {
            Some(t) => m.table(t).and_then(|t| t.measure(name).map(|x| (t, x))),
            None => m.measure(name),
        };
        let (t, x) = found.ok_or_else(|| format!("no measure named {}", dax_measure(name)))?;
        return Ok(ObjectRef::Measure {
            table: t.name.clone(),
            name: x.name.clone(),
        });
    }
    if let Some(name) = opt_str(p, "column")? {
        let t = opt_str(p, "table")?.ok_or("`column` needs its `table`")?;
        let t = m.table(t).ok_or_else(|| format!("no table named `{t}`"))?;
        let c = t
            .column(name)
            .ok_or_else(|| format!("table `{}` has no column `{name}`", t.name))?;
        return Ok(ObjectRef::Column {
            table: t.name.clone(),
            name: c.name.clone(),
        });
    }
    Err(
        "give what to follow: `field` (Table[Column], [Measure]), `measure`, `table` and \
         `column`, or `page` and `visual`"
            .into(),
    )
}

fn clip(s: &str) -> String {
    if s.chars().count() > MAX_TEXT {
        let mut t: String = s.chars().take(MAX_TEXT).collect();
        t.push('…');
        t
    } else {
        s.to_string()
    }
}

fn eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

struct Builder<'m> {
    m: &'m SemanticModel,
    renamer: Renamer<'m>,
    max_depth: usize,
    count: usize,
    truncated: bool,
    /// Objects already expanded somewhere in the tree.
    expanded: HashSet<String>,
    /// Objects on the path from the root to the node being built.
    path: Vec<String>,
}

impl<'m> Builder<'m> {
    fn new(m: &'m SemanticModel, max_depth: usize) -> Self {
        Self {
            m,
            renamer: Renamer::new(m),
            max_depth,
            count: 0,
            truncated: false,
            expanded: HashSet::new(),
            path: Vec::new(),
        }
    }

    /// Builds a node whose children `expand` makes, with the cycle, repeat and size guards.
    fn guarded(
        &mut self,
        key: String,
        mut node: Map<String, Value>,
        depth: usize,
        expand: impl FnOnce(&mut Self, usize) -> Vec<Value>,
    ) -> Value {
        self.count = self.count.saturating_add(1);
        if self.path.contains(&key) {
            node.insert("cycle".into(), json!(true));
        } else if self.expanded.contains(&key) {
            node.insert("repeated".into(), json!(true));
        } else if depth >= self.max_depth || self.count >= MAX_NODES {
            self.truncated = true;
            node.insert("truncated".into(), json!(true));
        } else {
            self.expanded.insert(key.clone());
            self.path.push(key);
            let children = expand(self, depth.saturating_add(1));
            self.path.pop();
            if !children.is_empty() {
                node.insert("children".into(), Value::Array(children));
            }
        }
        Value::Object(node)
    }

    /// The node of a model object.
    fn node(&mut self, obj: &ObjectRef, depth: usize) -> Value {
        let m = self.m;
        match obj {
            ObjectRef::Measure { table, name } => {
                let found = m
                    .table(table)
                    .and_then(|t| t.measure(name).map(|x| (t, x)))
                    .or_else(|| m.measure(name));
                let Some((t, x)) = found else {
                    return self.missing(&dax_measure(name));
                };
                let mut n = Map::new();
                n.insert("kind".into(), json!("measure"));
                n.insert("table".into(), json!(t.name));
                n.insert("name".into(), json!(x.name));
                n.insert("label".into(), json!(dax_measure(&x.name)));
                n.insert("expression".into(), json!(clip(&x.expression)));
                let key = format!("m|{}", x.name.to_lowercase());
                let (home, text) = (t.name.clone(), x.expression.clone());
                self.guarded(key, n, depth, |b, d| b.dax(&text, Some(&home), false, d))
            }
            ObjectRef::Column { table, name } => {
                let Some(t) = m.table(table) else {
                    return self.missing(&dax_column(table, name));
                };
                let Some(c) = t.column(name) else {
                    return self.missing(&dax_column(table, name));
                };
                let mut n = Map::new();
                n.insert("kind".into(), json!("column"));
                n.insert("table".into(), json!(t.name));
                n.insert("name".into(), json!(c.name));
                n.insert("label".into(), json!(dax_column(&t.name, &c.name)));
                n.insert("calculated".into(), json!(c.expression.is_some()));
                if let Some(e) = &c.expression {
                    n.insert("expression".into(), json!(clip(e)));
                }
                let key = format!("c|{}|{}", t.name.to_lowercase(), c.name.to_lowercase());
                let table = t.name.clone();
                let expression = c.expression.clone();
                let source = c.source_column.clone().unwrap_or_else(|| c.name.clone());
                self.guarded(key, n, depth, |b, d| match expression {
                    Some(e) => b.dax(&e, Some(&table), true, d),
                    None => b.data_column(&table, &source, d),
                })
            }
            ObjectRef::Table { name } => {
                let Some(t) = m.table(name) else {
                    return self.missing(&format!("'{name}'"));
                };
                let calc = bicraft_dax::deps::calculated_table_expression(t).map(str::to_string);
                let mut n = Map::new();
                n.insert("kind".into(), json!("table"));
                n.insert("name".into(), json!(t.name));
                n.insert("label".into(), json!(format!("'{}'", t.name)));
                n.insert("calculated".into(), json!(calc.is_some()));
                if let Some(e) = &calc {
                    n.insert("expression".into(), json!(clip(e)));
                }
                let key = format!("t|{}", t.name.to_lowercase());
                let table = t.name.clone();
                self.guarded(key, n, depth, |b, d| match calc {
                    Some(e) => b.dax(&e, None, false, d),
                    None => b.table_query(&table, d),
                })
            }
            ObjectRef::RowFilter { .. } => self.missing(&obj.to_string()),
        }
    }

    fn missing(&mut self, label: &str) -> Value {
        self.count = self.count.saturating_add(1);
        json!({"kind": "unknown", "label": label, "reason": "the model has no such object"})
    }

    /// The children of a DAX expression: the relationships it crosses, then what it reads.
    fn dax(&mut self, text: &str, home: Option<&str>, row: bool, depth: usize) -> Vec<Value> {
        let site = Site {
            home,
            row_context: row,
            udf: false,
        };
        let Some(refs) = self.renamer.references_as_used(text, site) else {
            self.count = self.count.saturating_add(1);
            return vec![json!({"kind": "unknown",
                "reason": "the expression does not parse: its references are not known"})];
        };
        let mut out = self.relationships(text, home, &refs);
        for r in &refs {
            if self.count >= MAX_NODES {
                self.truncated = true;
                break;
            }
            out.push(self.node(r, depth));
        }
        out
    }

    /// The relationship nodes of the `RELATED`-like calls of `text`.
    fn relationships(&mut self, text: &str, home: Option<&str>, refs: &[ObjectRef]) -> Vec<Value> {
        let m = self.m;
        let mut starts: Vec<String> = home.into_iter().map(str::to_string).collect();
        for r in refs {
            if let ObjectRef::Column { table, .. } | ObjectRef::Table { name: table } = r
                && !starts.iter().any(|s| eq(s, table))
            {
                starts.push(table.clone());
            }
        }
        let mut out = Vec::new();
        let mut seen: Vec<(String, usize)> = Vec::new();
        for (function, args) in rel_calls(text) {
            let found: Vec<usize> = match function.as_str() {
                "USERELATIONSHIP" | "CROSSFILTER" => {
                    let cols: Vec<(&str, &str)> = args
                        .iter()
                        .filter_map(|(t, c)| Some((t.as_str(), c.as_deref()?)))
                        .collect();
                    match cols.as_slice() {
                        [a, b, ..] => m
                            .relationships
                            .iter()
                            .position(|r| ends(r, *a, *b) || ends(r, *b, *a))
                            .into_iter()
                            .collect(),
                        _ => Vec::new(),
                    }
                }
                "RELATED" => match args.first() {
                    Some((t, Some(_))) => starts
                        .iter()
                        .filter(|s| !eq(s, t))
                        .filter_map(|s| path(&m.relationships, s, t))
                        .min_by_key(Vec::len)
                        .unwrap_or_default(),
                    _ => Vec::new(),
                },
                // RELATEDTABLE(T): from T (the many side) to the row's table
                _ => match args.first() {
                    Some((t, None)) => starts
                        .iter()
                        .filter(|s| !eq(s, t))
                        .filter_map(|s| path(&m.relationships, t, s))
                        .min_by_key(Vec::len)
                        .unwrap_or_default(),
                    _ => Vec::new(),
                },
            };
            if found.is_empty() {
                self.count = self.count.saturating_add(1);
                out.push(json!({"kind": "unknown", "function": function,
                    "reason": "no relationship of the model matches this call"}));
            }
            for i in found {
                if seen.iter().any(|(f, j)| *f == function && *j == i) {
                    continue;
                }
                seen.push((function.clone(), i));
                if let Some(r) = m.relationships.get(i) {
                    self.count = self.count.saturating_add(1);
                    out.push(json!({
                        "kind": "relationship",
                        "function": function,
                        "from": dax_column(&r.from_table, &r.from_column),
                        "to": dax_column(&r.to_table, &r.to_column),
                        "active": r.is_active,
                        "label": format!("{} → {}", dax_column(&r.from_table, &r.from_column),
                            dax_column(&r.to_table, &r.to_column)),
                    }));
                }
            }
        }
        out
    }

    /// The M query of import table `table`.
    fn table_m(&self, table: &str) -> Option<String> {
        self.m.table(table).and_then(|t| {
            t.partitions
                .iter()
                .find(|x| is_m(&x.source_type))
                .and_then(|x| x.expression.clone())
        })
    }

    /// The M of query `name`: a shared expression, else a table's partition.
    fn query_m(&self, name: &str) -> Option<(String, String)> {
        self.m
            .expressions
            .iter()
            .find(|e| e.name == name && (e.kind.is_empty() || eq(&e.kind, "m")))
            .map(|e| (e.name.clone(), e.expression.clone()))
            .or_else(|| {
                let t = self.m.tables.iter().find(|t| t.name == name)?;
                Some((t.name.clone(), self.table_m(&t.name)?))
            })
    }

    /// A data column's child: its query's column, or why there is none.
    fn data_column(&mut self, table: &str, source: &str, depth: usize) -> Vec<Value> {
        match self.table_m(table) {
            Some(text) => vec![self.query_column(table, &text, source, None, depth)],
            None => {
                let calc = self
                    .m
                    .table(table)
                    .and_then(bicraft_dax::deps::calculated_table_expression)
                    .is_some();
                if calc {
                    vec![self.node(
                        &ObjectRef::Table {
                            name: table.to_string(),
                        },
                        depth,
                    )]
                } else {
                    self.count = self.count.saturating_add(1);
                    vec![json!({"kind": "unknown",
                        "reason": "the table has no Power Query (M) partition"})]
                }
            }
        }
    }

    /// An import table used as a whole: its query's sources.
    fn table_query(&mut self, table: &str, _depth: usize) -> Vec<Value> {
        let Some(text) = self.table_m(table) else {
            return Vec::new();
        };
        self.count = self.count.saturating_add(1);
        let sources = sources_json(&text, None);
        vec![json!({"kind": "query", "query": table, "sources": sources})]
    }

    /// Column `column` of query `query` (M `text`) at step `step` (default: the result).
    fn query_column(
        &mut self,
        query: &str,
        text: &str,
        column: &str,
        step: Option<&str>,
        depth: usize,
    ) -> Value {
        let mut n = Map::new();
        n.insert("kind".into(), json!("query_column"));
        n.insert("query".into(), json!(query));
        n.insert("column".into(), json!(column));
        if let Some(s) = step {
            n.insert("step".into(), json!(s));
        }
        let key = format!("q|{query}|{}|{column}", step.unwrap_or(""));
        let (query, text, column, step) = (
            query.to_string(),
            text.to_string(),
            column.to_string(),
            step.map(str::to_string),
        );
        let t = trace(&text, &column, step.as_deref(), &Limits::default());
        let hops: Vec<Value> = t
            .hops
            .iter()
            .map(|h| {
                json!({"step": h.step, "function": h.function, "action": h.action,
                    "from": h.from, "to": h.to, "detail": h.detail})
            })
            .collect();
        n.insert("steps".into(), json!(hops));
        self.guarded(key, n, depth, |b, d| {
            b.count = b.count.saturating_add(1);
            match t.origin {
                Origin::Source { step, column, span } => {
                    vec![json!({"kind": "source", "query": query, "step": step,
                        "column": column, "sources": sources_json(&text, Some(span))})]
                }
                Origin::Query {
                    step,
                    query: other,
                    column,
                } => match b.query_m(&other) {
                    Some((name, m)) => vec![b.query_column(&name, &m, &column, None, d)],
                    None => vec![json!({"kind": "unknown", "query": query, "step": step,
                        "reason": format!("`{other}` is not a query of the model")})],
                },
                Origin::Computed {
                    step,
                    function,
                    expression,
                    reads,
                    before,
                } => {
                    let mut c = Map::new();
                    c.insert("kind".into(), json!("computed"));
                    c.insert("query".into(), json!(query));
                    c.insert("step".into(), json!(step));
                    c.insert("function".into(), json!(function));
                    c.insert("expression".into(), json!(expression));
                    c.insert("reads".into(), json!(reads));
                    let children: Vec<Value> = match &before {
                        Some(prev) => reads
                            .iter()
                            .map(|r| b.query_column(&query, &text, r, Some(prev), d))
                            .collect(),
                        None => Vec::new(),
                    };
                    if !children.is_empty() {
                        c.insert("children".into(), Value::Array(children));
                    }
                    vec![Value::Object(c)]
                }
                Origin::Unknown { step, reason } => {
                    vec![json!({"kind": "unknown", "query": query, "step": step, "reason": reason})]
                }
            }
        })
    }
}

/// The source calls of `text` (inside `span` when given) as `[{label, function}]`.
fn sources_json(text: &str, span: Option<std::ops::Range<usize>>) -> Value {
    json!(
        crate::query_deps::query_sources(text, span)
            .into_iter()
            .map(|(label, function)| json!({"label": label, "function": function}))
            .collect::<Vec<_>>()
    )
}

/// Whether relationship `r` joins column `a` (from) and `b` (to).
fn ends(r: &Relationship, a: (&str, &str), b: (&str, &str)) -> bool {
    eq(&r.from_table, a.0) && eq(&r.from_column, a.1) && eq(&r.to_table, b.0) && eq(&r.to_column, b.1)
}

/// The shortest path of active relationships from table `from` to table `to`, each from its
/// many side (`from_table`) to its one side, as relationship indexes.
fn path(rels: &[Relationship], from: &str, to: &str) -> Option<Vec<usize>> {
    let mut queue: VecDeque<(String, Vec<usize>)> = VecDeque::from([(from.to_string(), Vec::new())]);
    let mut seen: HashSet<String> = HashSet::from([from.to_lowercase()]);
    while let Some((at, way)) = queue.pop_front() {
        if way.len() >= MAX_PATH {
            continue;
        }
        for (i, r) in rels.iter().enumerate() {
            if !r.is_active || !eq(&r.from_table, &at) {
                continue;
            }
            let mut next = way.clone();
            next.push(i);
            if eq(&r.to_table, to) {
                return Some(next);
            }
            if seen.insert(r.to_table.to_lowercase()) {
                queue.push_back((r.to_table.clone(), next));
            }
        }
    }
    None
}

/// A table and column argument of a `RELATED`-like call: `T[c]`, or a table `T`.
type RelArg = (String, Option<String>);

/// The `RELATED`-like calls of `text`: the function (upper case) and its table and column
/// arguments (`T[c]` or a table `T`).
fn rel_calls(text: &str) -> Vec<(String, Vec<RelArg>)> {
    let toks = tokenize(text);
    let mut out = Vec::new();
    let mut i = 0usize;
    while let Some(t) = toks.get(i) {
        i = i.saturating_add(1);
        let TokenKind::Ident(f) = &t.kind else {
            continue;
        };
        let up = f.to_ascii_uppercase();
        if !REL_FUNCTIONS.contains(&up.as_str())
            || !matches!(toks.get(i).map(|t| &t.kind), Some(TokenKind::LParen))
        {
            continue;
        }
        let mut level = 0usize;
        let mut args = Vec::new();
        let mut j = i;
        while let Some(t) = toks.get(j) {
            j = j.saturating_add(1);
            match &t.kind {
                TokenKind::LParen => level = level.saturating_add(1),
                TokenKind::RParen => {
                    level = level.saturating_sub(1);
                    if level == 0 {
                        break;
                    }
                }
                TokenKind::Ident(name) | TokenKind::QuotedTable(name) if level == 1 => {
                    match toks.get(j).map(|t| &t.kind) {
                        Some(TokenKind::Bracket(c)) => args.push((name.clone(), Some(c.clone()))),
                        Some(TokenKind::Comma | TokenKind::RParen) => args.push((name.clone(), None)),
                        _ => {}
                    }
                }
                TokenKind::Eof => break,
                _ => {}
            }
        }
        out.push((up, args));
    }
    out
}
