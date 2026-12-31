//! DAX queries: `[DEFINE …] EVALUATE table [ORDER BY …] [START AT …] …`, as described by the
//! public "DAX queries" and "DAX user-defined functions" pages of the DAX reference.
//!
//! Validation reuses the expression validator rather than the binder's internals:
//! 1. the query's `TABLE`, `COLUMN` and `MEASURE` definitions are added to a clone of the model
//!    (a query table's columns are inferred from simple table expressions such as
//!    `SELECTCOLUMNS`, `ADDCOLUMNS`, `SUMMARIZECOLUMNS`, `DATATABLE`, `ROW` or `{…}`; when they
//!    cannot be, the table is *opaque* and references to its columns are not checked);
//! 2. every expression is validated on its own with [`validate`], prefixed with `VAR` bindings
//!    for the query variables (and function parameters) it references, and the diagnostics are
//!    mapped back to query offsets;
//! 3. query-level rules are checked here: `EVALUATE` needs a table, duplicate definitions,
//!    measures and columns on unknown tables, `START AT` arity and constants, user-defined
//!    function names, type hints, arity and recursion.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use bicraft_model::{Column, Measure, SemanticModel, Table};

use crate::ast::{Define, Expr, FunctionParam, Query, ShapeColumn, VisualShape};
use crate::lexer::{self, Token, TokenKind};
use crate::types::{Returns, ValueType};
use crate::udf::{UdfParam, UdfSignature};
use crate::udf_names::{Scoped, Site};
use crate::{Context, Diagnostic, ModelIndex, Raw, Severity, Span, Validation, parser, validate};

/// Parses a DAX query without binding it; returns the tree (if syntactically valid) and the
/// lexer/parser diagnostics.
pub fn parse_query(text: &str) -> (Option<Query>, Vec<Diagnostic>) {
    let mut raw = Vec::new();
    let tokens = crate::visual_calc::merge_axes(text, lexer::lex_query(text, &mut raw));
    let query = parser::parse_query(&tokens, &mut raw);
    (query, crate::locate_all(raw, text))
}

/// Validates a DAX query. Without a model only syntax, structure, arity and the query-level rules
/// are checked. `ctx.table` is ignored: a query has no home table.
pub fn validate_query(text: &str, ctx: &Context<'_>) -> Validation {
    validate_query_parsed(text, ctx).0
}

/// [`validate_query`], also returning the parsed query (what [`parse_query`] returns), so a caller
/// that runs the query does not lex and parse it a second time.
pub fn validate_query_parsed(text: &str, ctx: &Context<'_>) -> (Validation, Option<Query>) {
    let mut raw = Vec::new();
    let tokens = crate::visual_calc::merge_axes(text, lexer::lex_query(text, &mut raw));
    let query = parser::parse_query(&tokens, &mut raw);
    if let Some(q) = &query {
        let vtext = substitute_params(text, &tokens);
        let mut checker = Checker::new(q, &vtext, ctx.model);
        checker.param_spans = tokens
            .iter()
            .filter(|t| matches!(t.kind, TokenKind::Param(_)))
            .map(|t| t.span)
            .collect();
        checker.check(&mut raw);
    }
    raw.sort_by_key(|r| r.span.start);
    let diagnostics: Vec<Diagnostic> = crate::locate_all(raw, text);
    let valid = query.is_some() && diagnostics.iter().all(|d| d.severity != Severity::Error);
    (
        Validation {
            valid,
            diagnostics,
            result_type: None,
        },
        query,
    )
}

/// Replaces every `@param` with a string literal of the same byte length (`@p` → `""`,
/// `@name` → `"   "`), so expression slices can go through the expression validator with
/// unchanged offsets. XMLA parameters are typed as text, so a string is the right stand-in.
fn substitute_params(text: &str, tokens: &[Token]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for t in tokens {
        if !matches!(t.kind, TokenKind::Param(_)) {
            continue;
        }
        let (Some(before), Some(len)) = (text.get(last..t.span.start), t.span.end.checked_sub(t.span.start))
        else {
            continue;
        };
        out.push_str(before);
        out.push('"');
        out.extend(std::iter::repeat_n(' ', len.saturating_sub(2)));
        out.push('"');
        last = t.span.end;
    }
    out.push_str(text.get(last..).unwrap_or_default());
    out
}

/// What an expression evaluates to, as far as the query checker can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Table,
    Scalar,
    Unknown,
}

/// The code of the error of a query that was not checked whole ([`bicraft_env::deadline`]).
const OUT_OF_TIME: &str = "out-of-time";

/// Recursion limit for following variables, query tables and function bodies.
const MAX_INDIRECTION: usize = 64;

/// User-defined functions accept between 0 and 256 parameters.
const MAX_FUNCTION_PARAMS: usize = 256;

/// Beyond this many inferred columns (e.g. CROSSJOINs of CROSSJOINs) a table is treated as opaque.
const MAX_INFERRED_COLUMNS: usize = 4096;

/// Name of the synthetic table holding an EVALUATE's result columns while its ORDER BY is
/// validated, and the one holding the columns of table-valued query variables. Not writable in DAX.
const RESULT_TABLE: &str = "\u{1}evaluate result";
const VARS_TABLE: &str = "\u{1}query variables";

const TYPE_WORDS: &[&str] = &[
    "ANYVAL",
    "SCALAR",
    "TABLE",
    "ANYREF",
    "CALENDARREF",
    "COLUMNREF",
    "MEASUREREF",
    "TABLEREF",
];
const SUBTYPE_WORDS: &[&str] = &[
    "VARIANT", "INT64", "DECIMAL", "DOUBLE", "STRING", "DATETIME", "BOOLEAN", "NUMERIC",
];
const MODE_WORDS: &[&str] = &["VAL", "EXPR"];

/// Words a user-defined function may not be named after.
const RESERVED: &[&str] = &[
    "DEFINE", "EVALUATE", "MEASURE", "COLUMN", "TABLE", "FUNCTION", "VAR", "RETURN", "ORDER", "BY", "START",
    "AT", "ASC", "DESC", "IN", "NOT", "TRUE", "FALSE",
];

/// Whether `word` is a word of the query language, never a function's or a parameter's name.
pub(crate) fn is_query_word(word: &str) -> bool {
    one_of(RESERVED, word)
}

/// Functions that return a table (fallback while the typed catalog has no signature for them).
const TABLE_FUNCTIONS: &[&str] = &[
    "ADDCOLUMNS",
    "ADDMISSINGITEMS",
    "ALL",
    "ALLCROSSFILTERED",
    "ALLEXCEPT",
    "ALLNOBLANKROW",
    "ALLSELECTED",
    "CALCULATETABLE",
    "CALENDAR",
    "CALENDARAUTO",
    "CROSSJOIN",
    "CURRENTGROUP",
    "DATATABLE",
    "DATEADD",
    "DATESBETWEEN",
    "DATESINPERIOD",
    "DATESMTD",
    "DATESQTD",
    "DATESYTD",
    "DETAILROWS",
    "DISTINCT",
    "ENDOFMONTH",
    "ENDOFQUARTER",
    "ENDOFYEAR",
    "EXCEPT",
    "FILTER",
    "FILTERS",
    "FIRSTDATE",
    "FIRSTNONBLANK",
    "GENERATE",
    "GENERATEALL",
    "GENERATESERIES",
    "GROUPBY",
    "INDEX",
    "INTERSECT",
    "LASTDATE",
    "LASTNONBLANK",
    "NATURALINNERJOIN",
    "NATURALLEFTOUTERJOIN",
    "NEXTDAY",
    "NEXTMONTH",
    "NEXTQUARTER",
    "NEXTYEAR",
    "OFFSET",
    "PARALLELPERIOD",
    "PREVIOUSDAY",
    "PREVIOUSMONTH",
    "PREVIOUSQUARTER",
    "PREVIOUSYEAR",
    "RELATEDTABLE",
    "ROW",
    "SAMEPERIODLASTYEAR",
    "SAMPLE",
    "SELECTCOLUMNS",
    "STARTOFMONTH",
    "STARTOFQUARTER",
    "STARTOFYEAR",
    "SUBSTITUTEWITHINDEX",
    "SUMMARIZE",
    "SUMMARIZECOLUMNS",
    "TOPN",
    "TOPNSKIP",
    "TREATAS",
    "UNION",
    "VALUES",
    "WINDOW",
];

/// Catalog functions whose result shape depends on their arguments or that are not values.
const AMBIGUOUS_FUNCTIONS: &[&str] = &[
    "IF",
    "IF.EAGER",
    "SWITCH",
    "IFERROR",
    "COALESCE",
    "ERROR",
    "KEEPFILTERS",
    "REMOVEFILTERS",
    "USERELATIONSHIP",
    "CROSSFILTER",
    "ORDERBY",
    "PARTITIONBY",
    "MATCHBY",
];

fn one_of(list: &[&str], word: &str) -> bool {
    list.iter().any(|w| w.eq_ignore_ascii_case(word))
}

fn up(s: &str) -> String {
    s.to_ascii_uppercase()
}

struct Function<'q> {
    params: &'q [FunctionParam],
    body: &'q Expr,
    body_span: Span,
}

/// A query `TABLE`.
#[derive(Clone, Copy)]
struct QueryTable<'q> {
    expr: &'q Expr,
    shape: Option<&'q VisualShape>,
}

/// A column a table expression gives, as far as its text tells.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Inferred {
    pub(crate) name: String,
    /// The model column (table, column) it takes its name from.
    pub(crate) from: Option<(String, String)>,
}

impl Inferred {
    fn named(name: impl Into<String>) -> Self {
        Inferred {
            name: name.into(),
            from: None,
        }
    }
}

/// The columns of each table `query` defines, in order, `DENSIFY`'s and the query's `COLUMN`s
/// included; `None` where they cannot be told.
pub(crate) fn table_definitions(
    query: &Query,
    text: &str,
    model: &SemanticModel,
) -> Vec<(String, Option<Vec<Inferred>>)> {
    let mut checker = Checker::new(query, text, Some(model));
    let mut out: Vec<(String, Option<Vec<Inferred>>)> = Vec::new();
    for d in &query.defines {
        let Define::Table { name, shape, .. } = d else {
            continue;
        };
        if out.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            continue;
        }
        let key = up(name);
        let table = checker.tables.get(&key).copied();
        // its own expression reads the model table it hides
        let hides = model.table(name).is_some();
        if hides {
            checker.tables.remove(&key);
        }
        let mut columns = table.and_then(|t| checker.table_columns(&key, t, 0));
        if let Some(t) = table.filter(|_| hides) {
            let known = columns.clone().map(Rc::new);
            checker.columns.borrow_mut().insert(format!("T:{key}"), known);
            checker.tables.insert(key.clone(), t);
        }
        if let Some(c) = columns.as_mut().filter(|_| shape.is_none()) {
            c.extend(checker.calculations(&key).map(Inferred::named));
        }
        out.push((name.clone(), columns));
    }
    out
}

struct Checker<'q> {
    query: &'q Query,
    /// The query text with `@params` replaced (same offsets as the original).
    text: &'q str,
    model: Option<&'q SemanticModel>,
    /// Query variables by upper-case name: (name as written, expression). First definition wins.
    vars: HashMap<String, (&'q str, &'q Expr)>,
    /// Query tables by upper-case name.
    tables: HashMap<String, QueryTable<'q>>,
    functions: HashMap<String, Function<'q>>,
    /// Upper-case names of query tables whose columns could not be inferred.
    opaque: HashSet<String>,
    /// Some table-valued query variable or query table has unknown columns, so an unqualified
    /// `[Name]` might be one of them.
    any_opaque: bool,
    /// Memoized shapes of query variables (`V:NAME`) and user-defined functions (`F:NAME`).
    /// Without it, variables referencing variables could take exponential time.
    shapes: RefCell<HashMap<String, Shape>>,
    /// Memoized columns of query variables (`V:NAME`) and query tables (`T:NAME`).
    columns: RefCell<HashMap<String, Option<Rc<Vec<Inferred>>>>>,
    /// Spans of the `@parameters`, replaced by text literals for validation: what the validator
    /// infers from those stand-ins (runtime type warnings) does not apply to the real values.
    param_spans: Vec<Span>,
}

/// How one expression is validated.
struct Sub<'a> {
    table: Option<&'a str>,
    /// Function parameters in scope (function bodies only).
    params: &'a [FunctionParam],
    /// ORDER BY of an EVALUATE whose result columns are unknown.
    result_opaque: bool,
    /// An `EVALUATE` statement (or its `ORDER BY`), compiled as a whole when the query runs:
    /// comparisons of incompatible types fail it before any row is read.
    statement: bool,
}

impl<'q> Checker<'q> {
    fn new(query: &'q Query, text: &'q str, model: Option<&'q SemanticModel>) -> Self {
        let mut vars = HashMap::new();
        let mut tables = HashMap::new();
        let mut functions = HashMap::new();
        for d in &query.defines {
            match d {
                Define::Var { name, expr, .. } => {
                    vars.entry(up(name)).or_insert((name.as_str(), expr));
                }
                Define::Table {
                    name, expr, shape, ..
                } => {
                    tables.entry(up(name)).or_insert(QueryTable {
                        expr,
                        shape: shape.as_deref(),
                    });
                }
                Define::Function {
                    name,
                    params,
                    body,
                    body_span,
                    ..
                } => {
                    functions.entry(up(name)).or_insert(Function {
                        params,
                        body,
                        body_span: *body_span,
                    });
                }
                Define::Measure { .. } | Define::Column { .. } => {}
            }
        }
        Self {
            query,
            text,
            model,
            vars,
            tables,
            functions,
            opaque: HashSet::new(),
            any_opaque: false,
            shapes: RefCell::new(HashMap::new()),
            columns: RefCell::new(HashMap::new()),
            param_spans: Vec::new(),
        }
    }

    /// `compute` memoized under `key`; a cycle (or a key being computed) reads as `Unknown`.
    fn memo_shape(&self, key: String, compute: impl FnOnce() -> Shape) -> Shape {
        let cached = self.shapes.borrow().get(&key).copied();
        if let Some(s) = cached {
            return s;
        }
        self.shapes.borrow_mut().insert(key.clone(), Shape::Unknown);
        let s = compute();
        self.shapes.borrow_mut().insert(key, s);
        s
    }

    fn memo_columns(
        &self,
        key: String,
        compute: impl FnOnce() -> Option<Vec<Inferred>>,
    ) -> Option<Rc<Vec<Inferred>>> {
        let cached = self.columns.borrow().get(&key).cloned();
        if let Some(c) = cached {
            return c;
        }
        self.columns.borrow_mut().insert(key.clone(), None);
        let c = compute().map(Rc::new);
        self.columns.borrow_mut().insert(key, c.clone());
        c
    }

    /// Query variables may reference variables defined after them, but not themselves.
    fn check_var_cycles(&self, diags: &mut Vec<Raw>) {
        let mut spans: HashMap<String, Span> = HashMap::new();
        for d in &self.query.defines {
            if let Define::Var { name, name_span, .. } = d {
                spans.entry(up(name)).or_insert(*name_span);
            }
        }
        let edges: HashMap<&str, Vec<String>> = self
            .vars
            .iter()
            .map(|(k, (_, e))| {
                // Inside its own definition a variable named like a model table is that table
                // (`DEFINE VAR Product = FILTER(Product, …)`, engine verdict `var-shadowing-025`).
                let own_table = self.model.is_some_and(|m| m.table(k).is_some());
                let deps = referenced_names(e)
                    .into_iter()
                    .filter(|n| self.vars.contains_key(n) && !(own_table && n == k))
                    .collect();
                (k.as_str(), deps)
            })
            .collect();
        // 1 = on the DFS stack, 2 = done.
        let mut state: HashMap<&str, u8> = HashMap::new();
        let mut reported = HashSet::new();
        let mut roots: Vec<&str> = edges.keys().copied().collect();
        roots.sort_unstable();
        for root in roots {
            if state.contains_key(root) {
                continue;
            }
            state.insert(root, 1);
            let mut stack: Vec<(&str, usize)> = vec![(root, 0)];
            while let Some((node, i)) = stack.last().copied() {
                let next = edges.get(node).and_then(|deps| deps.get(i));
                let Some(next) = next else {
                    state.insert(node, 2);
                    stack.pop();
                    continue;
                };
                if let Some(top) = stack.last_mut() {
                    top.1 = i.saturating_add(1);
                }
                match state.get(next.as_str()) {
                    Some(1) => {
                        if reported.insert(next.clone())
                            && let Some(span) = spans.get(next)
                        {
                            diags.push(Raw::error(
                                "circular-definition",
                                *span,
                                format!(
                                    "query variable `{}` depends on itself",
                                    self.vars.get(next).map_or("", |v| v.0)
                                ),
                            ));
                        }
                    }
                    Some(_) => {}
                    None => {
                        state.insert(next.as_str(), 1);
                        stack.push((next.as_str(), 0));
                    }
                }
            }
        }
    }

    fn check(mut self, diags: &mut Vec<Raw>) {
        self.check_definitions(diags);
        self.check_var_cycles(diags);
        let model = self.model;
        let mut aug = model.map(|m| self.augment(m, diags));
        if let Some(Aug::Full(m)) = &aug {
            self.check_used_cycles(m, diags);
        }
        let q = self.query;
        {
            // (each definition may name the others: looked for from the first one, thousands of them would take a minute)
            let index = match &aug {
                Some(Aug::Full(m)) if q.defines.len() >= INDEXED_DEFINES => Some(ModelIndex::new(m)),
                _ => None,
            };
            let indexed = index.as_ref().map(Aug::Indexed);
            let within = indexed.as_ref().or(aug.as_ref());
            for d in &q.defines {
                self.check_define(d, within, diags);
            }
        }
        self.check_calculations(diags);
        for st in &q.statements {
            self.validate_expr(
                &st.expr,
                st.expr_span,
                &Sub {
                    table: None,
                    params: &[],
                    result_opaque: false,
                    statement: true,
                },
                aug.as_ref(),
                diags,
            );
            if self.shape(&st.expr, &mut Vec::new(), 0) == Shape::Scalar {
                diags.push(Raw::error(
                    "evaluate-needs-table",
                    st.expr_span,
                    "EVALUATE needs a table expression; wrap a scalar in a table constructor { … } or ROW(\"Name\", …)",
                ));
            }
            if !st.order_by.is_empty() {
                let columns = self.infer_columns(&st.expr, 0);
                let result_opaque = columns.is_none();
                if let (Some(m), Some(cols)) = (aug.as_mut(), columns) {
                    m.push(synthetic_table(RESULT_TABLE, cols));
                }
                for key in &st.order_by {
                    self.validate_expr(
                        &key.expr,
                        key.expr_span,
                        &Sub {
                            table: None,
                            params: &[],
                            result_opaque,
                            statement: true,
                        },
                        aug.as_ref(),
                        diags,
                    );
                    if self.shape(&key.expr, &mut Vec::new(), 0) == Shape::Table {
                        diags.push(Raw::error(
                            "order-by-needs-scalar",
                            key.expr_span,
                            "an ORDER BY key must be a scalar expression or a column, not a table",
                        ));
                    }
                }
                if let Some(m) = aug.as_mut()
                    && !result_opaque
                {
                    m.pop();
                }
            }
            if let Some(extra) = st.start_at.get(st.order_by.len()..)
                && let (Some(first), Some(last)) = (extra.first(), extra.last())
            {
                diags.push(Raw::error(
                    "start-at-too-many-values",
                    Span {
                        start: first.span().start,
                        end: last.span().end,
                    },
                    format!(
                        "START AT has {} value(s) but ORDER BY has only {} key(s)",
                        st.start_at.len(),
                        st.order_by.len()
                    ),
                ));
            }
            for v in &st.start_at {
                if !is_constant(v, 0) {
                    diags.push(Raw::error(
                        "start-at-not-constant",
                        v.span(),
                        "a START AT value must be a constant or an @parameter, not an expression",
                    ));
                }
            }
        }
        self.check_function_calls(aug.as_ref(), diags);
    }

    /// A circular dependency among query measures and columns fails the query when an `EVALUATE`
    /// statement reaches it; a cycle nothing evaluates is ignored, as by the engine. A query
    /// measure overrides a model measure of the same name for the query's own references only:
    /// model measures keep using the model's definitions, so only edges between query-defined
    /// objects can close such a cycle.
    fn check_used_cycles(&self, aug: &SemanticModel, diags: &mut Vec<Raw>) {
        use crate::deps::ObjectRef;
        let defined: Vec<ObjectRef> = self
            .query
            .defines
            .iter()
            .filter_map(|d| match d {
                Define::Measure { table, name, .. } => Some(ObjectRef::Measure {
                    table: table.clone(),
                    name: name.clone(),
                }),
                Define::Column { table, name, .. } => Some(ObjectRef::Column {
                    table: table.clone(),
                    name: name.clone(),
                }),
                _ => None,
            })
            .collect();
        if defined.is_empty() {
            return;
        }
        let g = crate::deps::dependencies(aug);
        let ours: HashSet<usize> = defined.iter().filter_map(|o| g.index_of(o)).collect();
        let next = |i: usize| -> Vec<usize> {
            g.edges
                .get(i)
                .map(|e| e.iter().copied().filter(|j| ours.contains(j)).collect())
                .unwrap_or_default()
        };
        // Objects on a cycle made of query-defined objects only (Tarjan, linear time).
        let restricted: Vec<Vec<usize>> = (0..g.nodes.len()).map(next).collect();
        let cyclic: HashSet<usize> = crate::deps::cyclic_components(&restricted)
            .into_iter()
            .flatten()
            .collect();
        if cyclic.is_empty() {
            return;
        }
        let on_cycle = |i: usize| cyclic.contains(&i);
        for st in &self.query.statements {
            // What the statement uses, through query variables and tables too.
            let mut texts: Vec<Span> = vec![st.expr_span];
            texts.extend(st.order_by.iter().map(|k| k.expr_span));
            let mut exprs: Vec<&Expr> = vec![&st.expr];
            exprs.extend(st.order_by.iter().map(|k| &k.expr));
            let mut seen: HashSet<String> = HashSet::new();
            let mut budget = 10_000usize;
            while let Some(e) = exprs.pop() {
                let Some(left) = budget.checked_sub(1) else { break };
                budget = left;
                for name in referenced_names(e) {
                    if !seen.insert(name.clone()) {
                        continue;
                    }
                    if let Some((_, v)) = self.vars.get(&name) {
                        exprs.push(v);
                    } else if let Some(t) = self.tables.get(&name) {
                        exprs.push(t.expr);
                    }
                }
            }
            for d in &self.query.defines {
                if let Define::Var { name, expr_span, .. } | Define::Table { name, expr_span, .. } = d
                    && seen.contains(&up(name))
                {
                    texts.push(*expr_span);
                }
            }
            let mut stack: Vec<usize> = Vec::new();
            for span in texts {
                for obj in crate::deps::expression_dependencies(aug, self.slice(span), None, false) {
                    if let Some(i) = g.index_of(&obj).filter(|i| ours.contains(i)) {
                        stack.push(i);
                    }
                }
            }
            let mut visited: HashSet<usize> = HashSet::new();
            let mut found = None;
            while let Some(i) = stack.pop() {
                if !visited.insert(i) {
                    continue;
                }
                if on_cycle(i) {
                    found = g.nodes.get(i);
                    break;
                }
                stack.extend(next(i));
            }
            if let Some(obj) = found {
                diags.push(Raw::error(
                    "circular-dependency",
                    st.expr_span,
                    format!(
                        "circular dependency: this EVALUATE uses {obj}, which depends on itself through the query's definitions"
                    ),
                ));
            }
        }
    }

    /// Duplicates, misplaced measures and columns, function names, parameters and type hints.
    fn check_definitions(&self, diags: &mut Vec<Raw>) {
        let mut seen: HashSet<(&'static str, String)> = HashSet::new();
        for d in &self.query.defines {
            let key = match d {
                Define::Column { table, name, .. } => format!("{}[{}]", up(table), up(name)),
                _ => up(d.name()),
            };
            if !seen.insert((d.kind(), key)) {
                diags.push(Raw::error(
                    "duplicate-definition",
                    d.name_span(),
                    format!(
                        "{} `{}` is defined more than once in this query",
                        d.kind().to_ascii_uppercase(),
                        d.name()
                    ),
                ));
            }
            match d {
                Define::Measure {
                    table, table_span, ..
                }
                | Define::Column {
                    table, table_span, ..
                } => {
                    if let Some(m) = self.model
                        && m.table(table).is_none()
                        && !self.tables.contains_key(&up(table))
                    {
                        diags.push(Raw::error(
                            "unknown-table",
                            *table_span,
                            format!(
                                "unknown table `{table}`: a query {} must belong to a model table or a table defined with TABLE",
                                d.kind().to_ascii_uppercase()
                            ),
                        ));
                    }
                }
                Define::Function {
                    name,
                    name_span,
                    params,
                    body,
                    ..
                } => self.check_function(name, *name_span, params, body, diags),
                Define::Var { .. } | Define::Table { .. } => {}
            }
        }
    }

    fn check_function(
        &self,
        name: &str,
        name_span: Span,
        params: &[FunctionParam],
        body: &Expr,
        diags: &mut Vec<Raw>,
    ) {
        if crate::lookup_function(name).is_some()
            || crate::signature(name).is_some()
            || one_of(RESERVED, name)
            || crate::reserved::is_reserved_name(name)
        {
            diags.push(Raw::error(
                "function-name-reserved",
                name_span,
                format!("`{name}` is a built-in DAX function or a reserved word"),
            ));
        } else if name.ends_with('.') || name.contains("..") {
            diags.push(Raw::error(
                "invalid-function-name",
                name_span,
                format!("`{name}`: a function name cannot end with a period or contain consecutive periods"),
            ));
        }
        if params.len() > MAX_FUNCTION_PARAMS {
            diags.push(Raw::error(
                "too-many-parameters",
                name_span,
                format!(
                    "`{name}` has {} parameters; a function takes at most {MAX_FUNCTION_PARAMS}",
                    params.len()
                ),
            ));
        }
        let mut seen = HashSet::new();
        for p in params {
            if p.name.contains('.') || one_of(RESERVED, &p.name) || crate::reserved::is_reserved_name(&p.name)
            {
                diags.push(Raw::error(
                    "invalid-parameter-name",
                    p.name_span,
                    format!("`{}` is not a valid parameter name (letters, digits and underscores; no reserved words)", p.name),
                ));
            }
            if !seen.insert(up(&p.name)) {
                diags.push(Raw::error(
                    "duplicate-definition",
                    p.name_span,
                    format!("parameter `{}` is declared more than once", p.name),
                ));
            }
            check_hints(p, diags);
            self.check_default(p, params, diags);
        }
        let up_name = up(name);
        let mut stack = vec![body];
        stack.extend(params.iter().filter_map(|p| p.default.as_ref()));
        while let Some(e) = stack.pop() {
            if let Expr::Call {
                name: callee,
                name_span,
                ..
            } = e
                && up(callee) == up_name
            {
                diags.push(Raw::error(
                    "recursive-function",
                    *name_span,
                    format!("`{name}` calls itself; user-defined functions cannot be recursive"),
                ));
            }
            push_children(e, &mut stack);
        }
    }

    /// A default expression cannot use another optional parameter of its function.
    fn check_default(&self, p: &FunctionParam, params: &[FunctionParam], diags: &mut Vec<Raw>) {
        let Some(default) = &p.default else { return };
        let optional: HashSet<String> = params
            .iter()
            .filter(|q| q.default.is_some())
            .map(|q| up(&q.name))
            .collect();
        for span in name_spans(default, &optional) {
            // a table of that name is meant instead
            let named = self.slice(span).trim_matches('\'');
            if self.model.is_some_and(|m| m.table(named).is_some()) || self.vars.contains_key(&up(named)) {
                continue;
            }
            diags.push(Raw::error(
                "default-uses-parameter",
                span,
                format!(
                    "the default of `{}` uses `{named}`: a default expression cannot refer to an optional parameter",
                    p.name
                ),
            ));
        }
    }

    /// Adds the query's tables, columns and measures to a clone of the model; without query
    /// tables, columns or measures (Desktop's visual queries: variables only), the variables'
    /// table is added beside the model instead ([`Aug::Overlay`]): no copy of the model.
    fn augment(&mut self, model: &'q SemanticModel, diags: &mut Vec<Raw>) -> Aug<'q> {
        let needs_copy = self.query.defines.iter().any(|d| {
            matches!(
                d,
                Define::Table { .. } | Define::Column { .. } | Define::Measure { .. }
            )
        });
        if !needs_copy && !force_copy() {
            let extra = self.vars_table().into_iter().collect();
            return Aug::Overlay(model, extra);
        }
        let mut aug = model.clone();
        let mut done = HashSet::new();
        let q = self.query;
        for d in &q.defines {
            let Define::Table {
                name,
                name_span,
                expr,
                shape,
                ..
            } = d
            else {
                continue;
            };
            if !done.insert(up(name)) {
                continue;
            }
            let columns = self.infer_columns(expr, 0).map(|mut cols| {
                // the column DENSIFY adds
                let densify = shape.as_ref().and_then(|s| s.densify.as_ref());
                cols.extend(densify.map(|c| c.name.clone()));
                cols
            });
            if columns.is_none() {
                self.opaque.insert(up(name));
                self.any_opaque = true;
                diags.push(Raw::warning(
                    "opaque-table",
                    *name_span,
                    format!("the columns of query table `{name}` could not be inferred; references to them are not checked"),
                ));
            }
            let columns = columns.unwrap_or_default();
            match aug.table_mut(name) {
                Some(existing) => {
                    diags.push(Raw::warning(
                        "shadows-model-table",
                        *name_span,
                        format!("query table `{name}` hides the model table of the same name"),
                    ));
                    existing.columns = columns.into_iter().map(new_column).collect();
                }
                None => aug.tables.push(synthetic_table(name, columns)),
            }
        }
        if let Some(t) = self.vars_table() {
            aug.tables.push(t);
        }
        for d in &q.defines {
            if let Define::Column {
                table,
                name,
                expr_span,
                ..
            } = d
            {
                // a visual calculation is no DAX the model's objects are checked with
                let expression = self
                    .shape_of(table)
                    .is_none()
                    .then(|| self.slice(*expr_span).to_string());
                if let Some(t) = aug.table_mut(table)
                    && t.column(name).is_none()
                {
                    t.columns.push(Column {
                        expression,
                        ..new_column(name.clone())
                    });
                }
            }
        }
        // A query measure overrides the model measure of the same name.
        let overridden: HashSet<String> = q
            .defines
            .iter()
            .filter_map(|d| match d {
                Define::Measure { table, name, .. } if aug.table(table).is_some() => Some(up(name)),
                _ => None,
            })
            .collect();
        if !overridden.is_empty() {
            for t in &mut aug.tables {
                t.measures.retain(|m| !overridden.contains(&up(&m.name)));
            }
        }
        let mut added = HashSet::new();
        for d in &q.defines {
            if let Define::Measure {
                table,
                name,
                expr_span,
                ..
            } = d
            {
                if !added.insert(up(name)) {
                    continue;
                }
                let expression = self.slice(*expr_span).to_string();
                if let Some(t) = aug.table_mut(table) {
                    t.measures.push(Measure {
                        name: name.clone(),
                        expression,
                        ..Default::default()
                    });
                }
            }
        }
        Aug::Full(Box::new(aug))
    }

    /// A table of the columns of table-valued query variables, so `[Name]` of e.g. a
    /// SELECTCOLUMNS variable resolves; unknown columns make unqualified references uncheckable.
    fn vars_table(&mut self) -> Option<Table> {
        let mut var_columns = Vec::new();
        let mut var_names: Vec<&(&str, &Expr)> = self.vars.values().collect();
        var_names.sort_by_key(|(n, _)| *n);
        for (_, expr) in var_names {
            if self.shape(expr, &mut Vec::new(), 0) != Shape::Table {
                continue;
            }
            match self.infer_columns(expr, 0) {
                Some(cols) => var_columns.extend(cols),
                None => self.any_opaque = true,
            }
        }
        (!var_columns.is_empty()).then(|| synthetic_table(VARS_TABLE, var_columns))
    }

    /// What the definition of the query's table `name` reads when the model has a table of that name: there the name is still
    /// the model's (`TABLE Sales = FILTER(Sales, …)`), with the measures the query gives it. `None`: it has none.
    fn with_the_models(&self, name: &str, aug: Option<&Aug<'_>>) -> Option<Aug<'q>> {
        let own = self.model?.table(name)?;
        let mut m = match aug? {
            Aug::Full(m) => (**m).clone(),
            Aug::Indexed(i) => i.model().clone(),
            Aug::Overlay(..) => return None,
        };
        let t = m.table_mut(name)?;
        t.columns.clone_from(&own.columns);
        Some(Aug::Full(Box::new(m)))
    }

    fn check_define(&self, d: &Define, aug: Option<&Aug<'_>>, diags: &mut Vec<Raw>) {
        let plain = |table| Sub {
            table,
            params: &[],
            result_opaque: false,
            statement: false,
        };
        match d {
            // `check_calculations`
            Define::Column { table, .. } if self.shape_of(table).is_some() => {}
            Define::Measure {
                table,
                expr,
                expr_span,
                ..
            }
            | Define::Column {
                table,
                expr,
                expr_span,
                ..
            } => {
                self.validate_expr(expr, *expr_span, &plain(Some(table)), aug, diags);
                if self.shape(expr, &mut Vec::new(), 0) == Shape::Table {
                    diags.push(Raw::error(
                        "expected-scalar",
                        *expr_span,
                        format!(
                            "a query {} must be a scalar expression, not a table",
                            d.kind().to_ascii_uppercase()
                        ),
                    ));
                }
            }
            Define::Var { expr, expr_span, .. } => {
                self.validate_expr(expr, *expr_span, &plain(None), aug, diags)
            }
            Define::Table {
                name,
                expr,
                expr_span,
                shape,
                ..
            } => {
                let hidden = self.with_the_models(name, aug);
                self.validate_expr(expr, *expr_span, &plain(None), hidden.as_ref().or(aug), diags);
                if let Some(shape) = shape {
                    self.check_shape(shape, self.infer_columns(expr, 0).as_deref(), diags);
                }
                if self.shape(expr, &mut Vec::new(), 0) == Shape::Scalar {
                    diags.push(Raw::error(
                        "expected-table",
                        *expr_span,
                        "a query TABLE needs a table expression; wrap a scalar in { … } or ROW(…)",
                    ));
                }
            }
            Define::Function {
                params,
                body,
                body_span,
                ..
            } => {
                // a default may read the parameters without one
                let required: Vec<FunctionParam> =
                    params.iter().filter(|p| p.default.is_none()).cloned().collect();
                let default = Sub {
                    params: &required,
                    ..plain(None)
                };
                for p in params {
                    if let (Some(e), Some(span)) = (&p.default, p.default_span) {
                        self.validate_expr(e, span, &default, aug, diags);
                    }
                }
                self.validate_expr(
                    body,
                    *body_span,
                    &Sub {
                        table: None,
                        params,
                        result_opaque: false,
                        statement: false,
                    },
                    aug,
                    diags,
                );
            }
        }
    }

    /// The visual shape of query table `table`.
    fn shape_of(&self, table: &str) -> Option<&'q VisualShape> {
        self.tables.get(&up(table))?.shape
    }

    /// The columns of query table `key` (upper case) when they can be told: its expression's, for
    /// a visual shape then `DENSIFY`'s and the calculations'.
    fn table_columns(&self, key: &str, t: QueryTable<'q>, depth: usize) -> Option<Vec<Inferred>> {
        let mut cols = self.inferred(t.expr, depth)?;
        if let Some(shape) = t.shape {
            cols.extend(shape.densify.iter().map(|c| Inferred::named(c.name.clone())));
            cols.extend(self.calculations(key).map(Inferred::named));
        }
        Some(cols)
    }

    /// The names of the `COLUMN` definitions of table `table`.
    fn calculations<'s>(&'s self, table: &'s str) -> impl Iterator<Item = String> + 's {
        self.query.defines.iter().filter_map(move |d| match d {
            Define::Column { table: t, name, .. } if t.eq_ignore_ascii_case(table) => Some(name.clone()),
            _ => None,
        })
    }

    /// The columns a visual shape names: each one of the table's (`columns`, `None` when unknown),
    /// in one place, on axes that exist and are given once.
    fn check_shape(&self, shape: &VisualShape, columns: Option<&[String]>, diags: &mut Vec<Raw>) {
        let mut axes = HashSet::new();
        let mut used = HashSet::new();
        let known = |c: &ShapeColumn, diags: &mut Vec<Raw>| {
            let Some(columns) = columns else { return };
            let found = columns.iter().filter(|n| n.eq_ignore_ascii_case(&c.name)).count();
            if found != 1 {
                diags.push(Raw::error(
                    "shape-column",
                    c.span,
                    if found == 0 {
                        format!("the table has no column [{}]", c.name)
                    } else {
                        format!(
                            "the table has {found} columns named [{}]: rename them with SELECTCOLUMNS",
                            c.name
                        )
                    },
                ));
            }
        };
        for axis in &shape.axes {
            if !one_of(&crate::visual_calc::AXES, &axis.name) {
                diags.push(Raw::error(
                    "shape-axis",
                    axis.name_span,
                    format!("`{}` is no axis: use ROWS, COLUMNS or ROWPAGES", axis.name),
                ));
            } else if !axes.insert(up(&axis.name)) {
                diags.push(Raw::error(
                    "shape-axis",
                    axis.name_span,
                    format!("axis {} is given more than once", up(&axis.name)),
                ));
            }
            for g in &axis.groups {
                for c in g.columns.iter().chain(&g.total) {
                    known(c, diags);
                    if !used.insert(up(&c.name)) {
                        diags.push(Raw::error(
                            "shape-column",
                            c.span,
                            format!("[{}] stands in the visual shape more than once", c.name),
                        ));
                    }
                }
            }
            axis.order_by.iter().for_each(|o| known(&o.column, diags));
        }
        if let (Some(c), Some(columns)) = (&shape.densify, columns)
            && columns.iter().any(|n| n.eq_ignore_ascii_case(&c.name))
        {
            diags.push(Raw::error(
                "shape-column",
                c.span,
                format!(
                    "DENSIFY adds a column: the table already has one named [{}]",
                    c.name
                ),
            ));
        }
    }

    /// The `COLUMN`s of a table with a visual shape are visual calculations
    /// (learn.microsoft.com/dax/virtual-column-statement-dax): they read the table's columns, walk
    /// its axes, and may refer to each other in any order but a circle.
    fn check_calculations(&self, diags: &mut Vec<Raw>) {
        let mut done = HashSet::new();
        for d in &self.query.defines {
            let Define::Table {
                name: table,
                name_span,
                expr,
                shape: Some(shape),
                ..
            } = d
            else {
                continue;
            };
            if !done.insert(up(table)) {
                continue;
            }
            let own = self.infer_columns(expr, 0);
            let mut fields: Vec<&str> = own.iter().flatten().map(String::as_str).collect();
            fields.extend(shape.densify.iter().map(|c| c.name.as_str()));
            let columns: HashSet<String> = fields.iter().map(|f| up(f)).collect();
            let calcs: Vec<(&str, Span, Span)> = self
                .query
                .defines
                .iter()
                .filter_map(|d| match d {
                    Define::Column {
                        table: t,
                        name,
                        name_span,
                        expr_span,
                        ..
                    } if t.eq_ignore_ascii_case(table) => Some((name.as_str(), *name_span, *expr_span)),
                    _ => None,
                })
                .collect();
            fields.extend(calcs.iter().map(|c| c.0));
            let mut refs: Vec<(String, Vec<String>)> = Vec::with_capacity(calcs.len());
            for (name, at, span) in calcs {
                if columns.contains(&up(name)) {
                    diags.push(Raw::error(
                        "duplicate-definition",
                        at,
                        format!("table `{table}` already has a column [{name}]"),
                    ));
                    continue;
                }
                let found = crate::visual_calc::check(self.slice(span), &fields, name);
                refs.push((name.to_string(), found.refs));
                for d in found.diagnostics {
                    let at = shifted(d.span, span.start);
                    if (d.code == "unknown-visual-field" && own.is_none())
                        || (d.code == "unknown-function" && self.defines_function(self.slice(at)))
                    {
                        continue;
                    }
                    diags.push(Raw {
                        severity: d.severity,
                        code: d.code,
                        message: d.message,
                        span: at,
                    });
                }
            }
            if let Err(message) = crate::visual_calc::order(&refs) {
                diags.push(Raw::error("circular-dependency", *name_span, message));
            }
        }
    }

    /// Whether `name` is a user-defined function of the query or the model.
    fn defines_function(&self, name: &str) -> bool {
        self.functions.contains_key(&up(name))
            || self
                .model
                .is_some_and(|m| crate::udf::model_function(m, name).is_some())
    }

    fn slice(&self, span: Span) -> &'q str {
        self.text.get(span.start..span.end).unwrap_or_default()
    }

    /// Validates one expression of the query with the expression validator. Query variables and
    /// function parameters it references are bound by a `VAR … RETURN` prefix whose diagnostics are
    /// dropped; the others are shifted back to query offsets.
    fn validate_expr(
        &self,
        expr: &Expr,
        span: Span,
        sub: &Sub<'_>,
        model: Option<&Aug<'_>>,
        diags: &mut Vec<Raw>,
    ) {
        let body = self.slice(span);
        if body.is_empty() {
            return;
        }
        // (a text of thousands of expressions is not checked past the time its caller has)
        if bicraft_env::deadline::passed() {
            if !diags.iter().any(|d| d.code == OUT_OF_TIME) {
                diags.push(Raw::error(
                    OUT_OF_TIME,
                    span,
                    "the time given ended while the query was checked",
                ));
            }
            return;
        }
        let referenced = referenced_names(expr);
        let mut prefix = String::new();
        let mut params_bound = HashSet::new();
        // Parameter references whose type the placeholder cannot represent (references, lazy or
        // untyped parameters): errors on them are reported as warnings.
        let mut loose_params = HashSet::new();
        // The parameters that may stand for a column.
        let mut lazy_params = HashSet::new();
        for p in sub.params {
            let key = up(&p.name);
            if !referenced.contains(&key) || !params_bound.insert(key.clone()) {
                continue;
            }
            let (placeholder, strict) = param_placeholder(p);
            if !strict {
                loose_params.insert(key);
            }
            if hint_words(p).any(|w| w == "EXPR" || w == "COLUMNREF" || w == "ANYREF") {
                lazy_params.insert(up(&p.name));
            }
            prefix.push_str(&format!("VAR {} = {placeholder} ", p.name));
        }
        for key in &referenced {
            if params_bound.contains(key) {
                continue;
            }
            if let Some((name, vexpr)) = self.vars.get(key) {
                let placeholder = if self.shape(vexpr, &mut Vec::new(), 0) == Shape::Table {
                    "{BLANK()}"
                } else {
                    "BLANK()"
                };
                prefix.push_str(&format!("VAR {name} = {placeholder} "));
            }
        }
        if !prefix.is_empty() {
            prefix.push_str("RETURN ");
        }
        let plen = prefix.len();
        prefix.push_str(body);
        let v = match model {
            Some(Aug::Overlay(base, extra)) => crate::validate_overlay(&prefix, base, extra, sub.table),
            Some(Aug::Indexed(ix)) => crate::validate_indexed(&prefix, ix, sub.table),
            Some(Aug::Full(m)) => validate(
                &prefix,
                &Context {
                    model: Some(&**m),
                    table: sub.table,
                },
            ),
            None => validate(
                &prefix,
                &Context {
                    model: None,
                    table: sub.table,
                },
            ),
        };
        let loose_spans = if loose_params.is_empty() {
            Vec::new()
        } else {
            name_spans(expr, &loose_params)
        };
        // Values replaced by stand-ins (`@parameters`, function parameters): type warnings about
        // the stand-ins say nothing about the real values.
        let mut stand_ins: Vec<Span> = self
            .param_spans
            .iter()
            .copied()
            .filter(|p| p.start >= span.start && p.end <= span.end)
            .collect();
        if !params_bound.is_empty() {
            stand_ins.extend(name_spans(expr, &params_bound));
        }
        for d in v.diagnostics {
            let Some(start) = d.span.start.checked_sub(plen) else {
                continue;
            };
            let mapped = Span {
                start: start.saturating_add(span.start),
                end: d.span.end.saturating_sub(plen).saturating_add(span.start),
            };
            let mut severity = d.severity;
            let mut code = d.code;
            let mut message = d.message;
            // the query's own function hides the model's of that name, and a parameter is not the
            // variable that stands in for it: `check_function_calls` checks both
            if matches!(code, "argument-type" | "wrong-argument-count")
                && (self.calls_defined(expr, mapped) || name_spans(expr, &params_bound).contains(&mapped))
            {
                continue;
            }
            if (code.starts_with("runtime-") || code == "incompatible-comparison")
                && stand_ins
                    .iter()
                    .any(|s| s.start < mapped.end.max(mapped.start.saturating_add(1)) && mapped.start < s.end)
            {
                continue;
            }
            if sub.statement && code == "runtime-incompatible-comparison" {
                severity = Severity::Error;
                code = "incompatible-comparison";
            }
            // A misplaced filter modifier fails whatever the data: the statement fails.
            if sub.statement && code == "runtime-misplaced-filter-modifier" {
                severity = Severity::Error;
                code = "misplaced-filter-modifier";
            }
            match code {
                "unknown-function" if self.functions.contains_key(&up(self.slice(mapped))) => continue,
                "unknown-column" => {
                    if column_table_at(expr, mapped).is_some_and(|t| self.opaque.contains(&up(t))) {
                        continue;
                    }
                }
                "unknown-reference" if sub.result_opaque || self.any_opaque => {
                    severity = Severity::Warning;
                    code = "unchecked-reference";
                    message = format!(
                        "{message} (it may be a column of a table whose columns could not be inferred)"
                    );
                }
                _ => {}
            }
            // `SUM ( c )` where `c` is passed as a reference: the column is the caller's
            if code == "column-ref-expected" && name_spans(expr, &lazy_params).contains(&mapped) {
                continue;
            }
            if severity == Severity::Error
                && loose_spans
                    .iter()
                    .any(|s| s.start < mapped.end.max(mapped.start + 1) && mapped.start < s.end)
            {
                severity = Severity::Warning;
                message = format!("{message} (not checked for reference or untyped function parameters)");
            }
            diags.push(Raw {
                severity,
                code,
                message,
                span: mapped,
            });
        }
    }

    /// Whether `span` is a call of a function the query defines, or one of its arguments.
    fn calls_defined(&self, expr: &Expr, span: Span) -> bool {
        let mut stack = vec![expr];
        while let Some(e) = stack.pop() {
            if let Expr::Call {
                name, args, span: s, ..
            } = e
                && self.functions.contains_key(&up(name))
                && (*s == span || args.iter().flatten().any(|a| a.span() == span))
            {
                return true;
            }
            push_children(e, &mut stack);
        }
        false
    }

    /// The signature of the user-defined function `name`: the query's, else the model's.
    fn signature_of(&self, name: &str) -> Option<(String, UdfSignature)> {
        if crate::lookup_function(name).is_some() {
            return None;
        }
        if let Some(f) = self.functions.get(&up(name)) {
            // hints that are wrong themselves are reported where the function is defined
            let mut wrong = Vec::new();
            f.params.iter().for_each(|p| check_hints(p, &mut wrong));
            if !wrong.is_empty() {
                return None;
            }
            let slice = |s: Span| self.slice(s).trim().to_string();
            return Some((
                name.to_string(),
                crate::udf::defined_signature(f.params, self.slice(f.body_span), &slice),
            ));
        }
        let (stored, text) = crate::udf::model_function(self.model?, name)?;
        Some((stored, crate::udf::parse_function(&text).ok()?))
    }

    /// Calls to user-defined functions: the arguments of the query's functions (the binder
    /// checks the model's), and the parameters a function's body passes on to another function.
    fn check_function_calls(&self, aug: Option<&Aug<'_>>, diags: &mut Vec<Raw>) {
        if self.functions.is_empty() {
            return;
        }
        let mut roots: Vec<(&Expr, &[FunctionParam])> = Vec::new();
        for d in &self.query.defines {
            match d {
                Define::Measure { expr, .. }
                | Define::Column { expr, .. }
                | Define::Var { expr, .. }
                | Define::Table { expr, .. } => roots.push((expr, &[])),
                Define::Function { params, body, .. } => {
                    roots.push((body, params));
                    roots.extend(params.iter().filter_map(|p| Some((p.default.as_ref()?, &[][..]))));
                }
            }
        }
        for st in &self.query.statements {
            roots.push((&st.expr, &[]));
            roots.extend(st.order_by.iter().map(|k| (&k.expr, &[][..])));
        }
        let empty = SemanticModel::default();
        let names = match aug {
            Some(Aug::Overlay(base, extra)) => crate::index::Names::Overlay(base, extra),
            Some(Aug::Indexed(ix)) => crate::index::Names::Index(ix),
            Some(Aug::Full(m)) => crate::index::Names::Scan(m),
            None => crate::index::Names::Scan(&empty),
        };
        let mut signatures: HashMap<String, Option<(String, UdfSignature)>> = HashMap::new();
        for (root, params) in roots {
            let own = crate::udf::defined_signature(params, "", &|_| String::new()).params;
            visit_calls(root, &mut Vec::new(), &mut |name, args, span, scope| {
                let Some((stored, sig)) = signatures
                    .entry(up(name))
                    .or_insert_with(|| self.signature_of(name))
                else {
                    return;
                };
                let parameter = |a: &Expr| -> Option<&UdfParam> {
                    match a {
                        Expr::Name { name, .. } if !scope.contains(&up(name)) => {
                            own.iter().find(|p| p.name.eq_ignore_ascii_case(name))
                        }
                        _ => None,
                    }
                };
                if self.functions.contains_key(&up(name)) {
                    // a parameter passed on is checked below, on its own type
                    let is_var = |n: &str| scope.contains(&up(n)) || self.vars.contains_key(&up(n));
                    let skip = |a: &Expr| parameter(a).is_some();
                    crate::udf::check_args(names, stored, sig, args, span, &is_var, &skip, diags);
                }
                for (to, a) in sig.params.iter().zip(args) {
                    if let Some(a) = a
                        && let Some(from) = parameter(a)
                        && let Some(problem) = crate::udf::passing_problem(from, to)
                    {
                        diags.push(Raw::error(
                            "argument-type",
                            a.span(),
                            format!(
                                "{stored}: parameter `{}` ({}) {problem}",
                                to.name,
                                to.hints_label()
                            ),
                        ));
                    }
                }
            });
        }
    }

    /// Whether an expression is a table or a scalar. `scope` holds the local `VAR`s in scope.
    fn shape(&self, expr: &Expr, scope: &mut Vec<(String, Shape)>, depth: usize) -> Shape {
        if depth > MAX_INDIRECTION {
            return Shape::Unknown;
        }
        let next = depth.saturating_add(1);
        match expr {
            Expr::Number { .. }
            | Expr::Str { .. }
            | Expr::Date { .. }
            | Expr::Bool { .. }
            | Expr::Column { .. }
            | Expr::Unary { .. }
            | Expr::Binary { .. }
            | Expr::Chain { .. } => Shape::Scalar,
            Expr::Tuple { .. } => Shape::Unknown,
            Expr::TableCtor { .. } => Shape::Table,
            Expr::Name { name, quoted, .. } => {
                if !quoted && name.starts_with('@') {
                    return Shape::Scalar;
                }
                // A variable wins over a table of the same name, even quoted.
                let key = up(name);
                if let Some((_, s)) = scope.iter().rev().find(|(n, _)| *n == key) {
                    return *s;
                }
                if let Some((_, v)) = self.vars.get(&key) {
                    return self.memo_shape(format!("V:{key}"), || self.shape(v, &mut Vec::new(), next));
                }
                if self.tables.contains_key(&key) || self.model.is_some_and(|m| m.table(name).is_some()) {
                    Shape::Table
                } else {
                    Shape::Unknown
                }
            }
            Expr::Var { bindings, body, .. } => {
                let mark = scope.len();
                for b in bindings {
                    let s = self.shape(&b.value, scope, next);
                    scope.push((up(&b.name), s));
                }
                let s = self.shape(body, scope, next);
                scope.truncate(mark);
                s
            }
            Expr::Call { name, .. } => {
                if crate::lookup_function(name).is_none()
                    && let Some(f) = self.functions.get(&up(name))
                {
                    let mut params = f.params.iter().map(|p| (up(&p.name), param_shape(p))).collect();
                    return self.memo_shape(format!("F:{}", up(name)), || {
                        self.shape(f.body, &mut params, next)
                    });
                }
                builtin_shape(name)
            }
        }
    }

    /// Column names of a table expression, when they can be told statically.
    fn infer_columns(&self, expr: &Expr, depth: usize) -> Option<Vec<String>> {
        let columns = self.inferred(expr, depth)?;
        Some(columns.into_iter().map(|c| c.name).collect())
    }

    /// The model column (table, column) whose name a reference `table[name]` gives a column: itself, or
    /// what a query table's column takes its name from; `[name]` is looked for in `rows`.
    fn source(
        &self,
        table: Option<&str>,
        name: &str,
        rows: &[Inferred],
        depth: usize,
    ) -> Option<(String, String)> {
        let of = |cols: &[Inferred]| {
            let c = cols.iter().find(|c| c.name.eq_ignore_ascii_case(name))?;
            c.from.clone()
        };
        let Some(table) = table else { return of(rows) };
        let key = up(table);
        if let Some(t) = self.tables.get(&key) {
            if depth > MAX_INDIRECTION {
                return None;
            }
            let next = depth.saturating_add(1);
            return of(&self.memo_columns(format!("T:{key}"), || self.table_columns(&key, *t, next))?);
        }
        let t = self.model?.table(table)?;
        Some((t.name.clone(), t.column(name)?.name.clone()))
    }

    /// The columns of a list of arguments ([`named_columns`]), those named by a reference with the
    /// column they take the name from (`rows`: the table whose rows the arguments read).
    fn with_sources(&self, columns: Vec<Written<'_>>, rows: &[Inferred], depth: usize) -> Vec<Inferred> {
        let one = |c: Written<'_>| match c {
            Written::Name(name) => Inferred::named(name),
            Written::Column(table, name) => Inferred {
                name: name.to_string(),
                from: self.source(table, name, rows, depth),
            },
        };
        columns.into_iter().map(one).collect()
    }

    /// The columns of a table expression, when they can be told statically.
    fn inferred(&self, expr: &Expr, depth: usize) -> Option<Vec<Inferred>> {
        if depth > MAX_INDIRECTION {
            return None;
        }
        let next = depth.saturating_add(1);
        match expr {
            Expr::TableCtor { rows, .. } => {
                let width = rows
                    .iter()
                    .map(|r| match r {
                        Expr::Tuple { items, .. } => items.len(),
                        _ => 1,
                    })
                    .max()
                    .unwrap_or(1);
                if width <= 1 {
                    Some(vec![Inferred::named("Value")])
                } else {
                    Some(
                        (1..=width)
                            .map(|i| Inferred::named(format!("Value{i}")))
                            .collect(),
                    )
                }
            }
            Expr::Name { name, .. } => {
                let key = up(name);
                if let Some((_, v)) = self.vars.get(&key) {
                    return self
                        .memo_columns(format!("V:{key}"), || self.inferred(v, next))
                        .map(|c| c.to_vec());
                }
                if let Some(t) = self.tables.get(&key) {
                    return self
                        .memo_columns(format!("T:{key}"), || self.table_columns(&key, *t, next))
                        .map(|c| c.to_vec());
                }
                let t = self.model?.table(name)?;
                Some(
                    t.columns
                        .iter()
                        .filter(|c| !c.is_row_number())
                        .map(|c| Inferred {
                            name: c.name.clone(),
                            from: Some((t.name.clone(), c.name.clone())),
                        })
                        .collect(),
                )
            }
            Expr::Var { bindings, body, .. } => {
                // Local variables are not followed: only a body that names none of them is inferred.
                let shadowed: HashSet<String> = bindings.iter().map(|b| up(&b.name)).collect();
                if referenced_names(body).iter().any(|n| shadowed.contains(n)) {
                    return None;
                }
                self.inferred(body, next)
            }
            Expr::Call { name, args, .. } => self.infer_call_columns(name, args, next),
            _ => None,
        }
    }

    fn infer_call_columns(&self, name: &str, args: &[Option<Expr>], depth: usize) -> Option<Vec<Inferred>> {
        let arg = |i: usize| args.get(i).and_then(Option::as_ref);
        // the table whose rows the arguments after it read
        let rows = || arg(0).and_then(|t| self.inferred(t, depth)).unwrap_or_default();
        let upper = up(name);
        match upper.as_str() {
            "SELECTCOLUMNS" => Some(self.with_sources(named_columns(args.get(1..)?, false)?, &rows(), depth)),
            "ADDCOLUMNS" => {
                let mut base = self.inferred(arg(0)?, depth)?;
                base.extend(self.with_sources(named_columns(args.get(1..)?, true)?, &[], depth));
                if base.len() > MAX_INFERRED_COLUMNS {
                    return None;
                }
                Some(base)
            }
            "SUMMARIZECOLUMNS" => Some(self.with_sources(named_columns(args, false)?, &[], depth)),
            "SUMMARIZE" | "GROUPBY" => {
                Some(self.with_sources(named_columns(args.get(1..)?, false)?, &rows(), depth))
            }
            "ROW" | "DATATABLE" => {
                let mut out = Vec::new();
                let pairs = if upper == "DATATABLE" {
                    args.get(..args.len().saturating_sub(1))?
                } else {
                    args
                };
                for a in pairs.iter().step_by(2) {
                    match a {
                        Some(Expr::Str { value, .. }) => out.push(Inferred::named(value.clone())),
                        _ => return None,
                    }
                }
                Some(out)
            }
            // The rows added have the table's columns.
            "ADDMISSINGITEMS" => {
                let table = args.iter().flatten().find(|a| {
                    !matches!(a, Expr::Column { .. })
                        && !matches!(a, Expr::Call { name, .. } if up(name).starts_with("ROLLUP"))
                })?;
                self.inferred(table, depth)
            }
            "GENERATESERIES" => Some(vec![Inferred::named("Value")]),
            "CALENDAR" | "CALENDARAUTO" => Some(vec![Inferred::named("Date")]),
            "FILTER" | "CALCULATETABLE" | "KEEPFILTERS" | "UNION" | "INTERSECT" | "EXCEPT"
            | "RELATEDTABLE" => self.inferred(arg(0)?, depth),
            "TOPN" | "SAMPLE" => self.inferred(arg(1)?, depth),
            "TOPNSKIP" => self.inferred(arg(2)?, depth),
            "DISTINCT" | "VALUES" | "ALL" | "ALLNOBLANKROW" | "ALLSELECTED" => {
                let all_columns: Option<Vec<Written<'_>>> = args
                    .iter()
                    .map(|a| match a {
                        Some(Expr::Column { table, name, .. }) => {
                            Some(Written::Column(table.as_deref(), name))
                        }
                        _ => None,
                    })
                    .collect();
                match all_columns {
                    Some(cols) if !cols.is_empty() => Some(self.with_sources(cols, &[], depth)),
                    _ if args.len() == 1 => self.inferred(arg(0)?, depth),
                    _ => None,
                }
            }
            "CROSSJOIN" | "NATURALINNERJOIN" | "NATURALLEFTOUTERJOIN" | "GENERATE" | "GENERATEALL" => {
                let mut out = Vec::new();
                for a in args {
                    out.extend(self.inferred(a.as_ref()?, depth)?);
                    if out.len() > MAX_INFERRED_COLUMNS {
                        return None;
                    }
                }
                Some(out)
            }
            _ => None,
        }
    }
}

/// `span` moved `by` bytes further.
fn shifted(span: Span, by: usize) -> Span {
    Span {
        start: span.start.saturating_add(by),
        end: span.end.saturating_add(by),
    }
}

/// A column as an argument list writes it: a new name, or a reference (table, column) whose name it
/// keeps.
enum Written<'e> {
    Name(&'e str),
    Column(Option<&'e str>, &'e str),
}

/// Columns of `SELECTCOLUMNS`/`SUMMARIZE`-style argument lists: `"Name", expression` pairs and
/// bare column references (which keep their name). Filter tables (calls, table names) are
/// skipped; with `pairs_only`, only `"Name", expression` pairs are accepted.
fn named_columns(args: &[Option<Expr>], pairs_only: bool) -> Option<Vec<Written<'_>>> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(a) = args.get(i) {
        match a {
            Some(Expr::Str { value, .. }) => {
                out.push(Written::Name(value));
                i = i.saturating_add(2);
                continue;
            }
            Some(Expr::Column { table, name, .. }) if !pairs_only => {
                out.push(Written::Column(table.as_deref(), name));
            }
            Some(Expr::Call { name, args, .. }) if !pairs_only && one_of(SUBTOTALS, name) => {
                rollup_columns(args, &mut out);
            }
            Some(Expr::Call { name, .. })
                if !pairs_only
                    && !name.eq_ignore_ascii_case("NONVISUAL")
                    && !name.eq_ignore_ascii_case("IGNORE") => {}
            Some(Expr::Name { .. }) if !pairs_only => {}
            _ => return None,
        }
        i = i.saturating_add(1);
    }
    Some(out)
}

/// The group-by modifiers that add subtotal rows.
const SUBTOTALS: &[&str] = &["ROLLUPADDISSUBTOTAL", "ROLLUP", "ROLLUPGROUP"];

/// The columns a group-by modifier adds: those it groups by and, for `ROLLUPADDISSUBTOTAL`, the
/// names of its is-subtotal columns (learn.microsoft.com/dax/summarizecolumns-function-dax). Its
/// filters add none.
fn rollup_columns<'e>(args: &'e [Option<Expr>], out: &mut Vec<Written<'e>>) {
    for a in args.iter().flatten() {
        match a {
            Expr::Column { table, name, .. } => out.push(Written::Column(table.as_deref(), name)),
            Expr::Str { value, .. } => out.push(Written::Name(value)),
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("ROLLUPGROUP") => {
                out.extend(args.iter().flatten().filter_map(|c| match c {
                    Expr::Column { table, name, .. } => Some(Written::Column(table.as_deref(), name)),
                    _ => None,
                }));
            }
            _ => {}
        }
    }
}

fn new_column(name: String) -> Column {
    Column {
        name,
        ..Default::default()
    }
}

#[cfg(test)]
thread_local! {
    /// Tests validate with a copy of the model too, to compare.
    pub(crate) static FORCE_COPY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn force_copy() -> bool {
    #[cfg(test)]
    {
        FORCE_COPY.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// The model a query's expressions are validated against: a copy of the model holding the
/// query's definitions, or the model itself with tables added after its own.
enum Aug<'q> {
    Full(Box<SemanticModel>),
    Overlay(&'q SemanticModel, Vec<Table>),
    /// The first with its names indexed, while many definitions are checked: no table is added to it.
    Indexed(&'q ModelIndex<'q>),
}

/// Definitions of a query from which an index of the names costs less than looking for each.
const INDEXED_DEFINES: usize = 16;

impl Aug<'_> {
    /// Adds a table after the others.
    fn push(&mut self, t: Table) {
        match self {
            Aug::Full(m) => m.tables.push(t),
            Aug::Overlay(_, extra) => extra.push(t),
            Aug::Indexed(_) => {}
        }
    }

    /// Removes the last table added.
    fn pop(&mut self) {
        match self {
            Aug::Full(m) => {
                m.tables.pop();
            }
            Aug::Overlay(_, extra) => {
                extra.pop();
            }
            Aug::Indexed(_) => {}
        }
    }
}

fn synthetic_table(name: &str, columns: Vec<String>) -> Table {
    Table {
        name: name.to_string(),
        columns: columns.into_iter().map(new_column).collect(),
        ..Default::default()
    }
}

fn builtin_shape(name: &str) -> Shape {
    if let Some(sig) = crate::signature(name) {
        match sig.returns {
            Returns::Fixed(ValueType::Table) => return Shape::Table,
            Returns::Fixed(ValueType::Scalar(_)) => return Shape::Scalar,
            _ => {}
        }
    }
    if one_of(TABLE_FUNCTIONS, name) {
        Shape::Table
    } else if one_of(AMBIGUOUS_FUNCTIONS, name) || crate::lookup_function(name).is_none() {
        Shape::Unknown
    } else {
        Shape::Scalar
    }
}

fn hint_words(p: &FunctionParam) -> impl Iterator<Item = String> + '_ {
    p.hints.iter().map(|h| up(&h.word))
}

fn param_shape(p: &FunctionParam) -> Shape {
    let words: Vec<String> = hint_words(p).collect();
    if words.iter().any(|w| w == "TABLE" || w == "TABLEREF") {
        Shape::Table
    } else if words.iter().any(|w| w == "SCALAR" || one_of(SUBTYPE_WORDS, w)) {
        Shape::Scalar
    } else {
        Shape::Unknown
    }
}

/// The stand-in value bound to a function parameter while its body is validated, and whether
/// that stand-in has the parameter's real shape (scalar or table passed by value).
fn param_placeholder(p: &FunctionParam) -> (&'static str, bool) {
    let words: Vec<String> = hint_words(p).collect();
    let by_value = !words.iter().any(|w| w == "EXPR" || w.ends_with("REF"));
    match param_shape(p) {
        Shape::Table => ("{BLANK()}", by_value),
        Shape::Scalar => ("BLANK()", by_value),
        Shape::Unknown => ("BLANK()", false),
    }
}

/// Type hints: `[type] [subtype] [mode]`, each at most once, in that order.
fn check_hints(p: &FunctionParam, diags: &mut Vec<Raw>) {
    let mut last_rank = 0usize;
    let mut type_word: Option<String> = None;
    for h in &p.hints {
        let w = up(&h.word);
        let rank = if one_of(TYPE_WORDS, &w) {
            1
        } else if one_of(SUBTYPE_WORDS, &w) {
            2
        } else if one_of(MODE_WORDS, &w) {
            3
        } else {
            diags.push(Raw::error(
                "unknown-type-hint",
                h.span,
                format!(
                    "unknown type hint `{}` (types: AnyVal, Scalar, Table, AnyRef, CalendarRef, ColumnRef, MeasureRef, TableRef; subtypes: Variant, Int64, Decimal, Double, String, DateTime, Boolean, Numeric; modes: val, expr)",
                    h.word
                ),
            ));
            return;
        };
        let problem = if rank <= last_rank {
            Some("type hints are written once each, in the order type, subtype, mode".to_string())
        } else if rank == 2 && type_word.as_deref().is_some_and(|t| t != "SCALAR") {
            Some(format!(
                "a subtype applies only to Scalar parameters, not {}",
                type_word.as_deref().unwrap_or_default()
            ))
        } else if w == "VAL" && type_word.as_deref().is_some_and(|t| t.ends_with("REF")) {
            Some("reference parameters are always passed as expr".to_string())
        } else {
            None
        };
        if let Some(message) = problem {
            diags.push(Raw::error("invalid-type-hint", h.span, message));
            return;
        }
        if rank == 1 {
            type_word = Some(w);
        }
        last_rank = rank;
    }
}

/// `START AT` values: literals, signed numbers, `@parameters` and calls such as `DATE(2024, 1, 1)`
/// or `BLANK()` whose arguments are constants.
fn is_constant(e: &Expr, depth: usize) -> bool {
    if depth > MAX_INDIRECTION {
        return false;
    }
    match e {
        Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
        Expr::Unary { op, operand, .. } => {
            (op == "-" || op == "+") && matches!(**operand, Expr::Number { .. })
        }
        Expr::Name { name, quoted, .. } => !quoted && name.starts_with('@'),
        Expr::Call { name, args, .. } => {
            one_of(&["DATE", "TIME", "BLANK", "TRUE", "FALSE"], name)
                && args
                    .iter()
                    .flatten()
                    .all(|a| is_constant(a, depth.saturating_add(1)))
        }
        _ => false,
    }
}

/// Given a call's name, arguments and span, and the variables in scope (upper case).
type OnCall<'a> = dyn FnMut(&str, &[Option<Expr>], Span, &[String]) + 'a;

/// Runs `f` on every call of `e`: its name, its arguments, its span and the variables in scope
/// (upper case). As deep as the parser nests expressions ([`crate::MAX_DEPTH`]).
fn visit_calls(e: &Expr, scope: &mut Vec<String>, f: &mut OnCall<'_>) {
    if let Expr::Var { bindings, body, .. } = e {
        let depth = scope.len();
        for b in bindings {
            // a variable is visible only after its own definition
            visit_calls(&b.value, scope, f);
            scope.push(up(&b.name));
        }
        visit_calls(body, scope, f);
        scope.truncate(depth);
        return;
    }
    if let Expr::Call { name, args, span, .. } = e {
        f(name, args, *span, scope);
    }
    let mut children = Vec::new();
    push_children(e, &mut children);
    for c in children {
        visit_calls(c, scope, f);
    }
}

pub(crate) fn push_children<'e>(e: &'e Expr, stack: &mut Vec<&'e Expr>) {
    match e {
        Expr::Call { args, .. } => stack.extend(args.iter().flatten()),
        Expr::Unary { operand, .. } => stack.push(operand),
        Expr::Binary { lhs, rhs, .. } => {
            stack.push(lhs);
            stack.push(rhs);
        }
        Expr::Chain { operands, .. } => stack.extend(operands.iter()),
        Expr::Var { bindings, body, .. } => {
            stack.extend(bindings.iter().map(|b| &b.value));
            stack.push(body);
        }
        Expr::TableCtor { rows, .. } => stack.extend(rows.iter()),
        Expr::Tuple { items, .. } => stack.extend(items.iter()),
        Expr::Number { .. }
        | Expr::Str { .. }
        | Expr::Date { .. }
        | Expr::Bool { .. }
        | Expr::Name { .. }
        | Expr::Column { .. } => {}
    }
}

/// Upper-case names an expression may resolve as variables: bare names and the table part of
/// `table[column]` references.
fn referenced_names(expr: &Expr) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut stack = vec![expr];
    while let Some(e) = stack.pop() {
        match e {
            Expr::Name { name, quoted, .. } if *quoted || !name.starts_with('@') => {
                out.insert(up(name));
            }
            Expr::Column { table: Some(t), .. } => {
                out.insert(up(t));
            }
            _ => {}
        }
        push_children(e, &mut stack);
    }
    out
}

/// Spans of the bare names in `names` (upper-case) inside an expression, but those that read a
/// variable the expression defines.
fn name_spans(expr: &Expr, names: &HashSet<String>) -> Vec<Span> {
    let mut out = Vec::new();
    Scoped::default().walk(expr, &mut |_, site| {
        if let Site::Name {
            name,
            span,
            var: None,
        }
        | Site::Qualifier {
            name,
            span,
            var: None,
        } = site
            && names.contains(&up(name))
        {
            out.push(span);
        }
    });
    out
}

/// The table of the `table[column]` reference at exactly `span`.
fn column_table_at(expr: &Expr, span: Span) -> Option<&str> {
    let mut stack = vec![expr];
    while let Some(e) = stack.pop() {
        if let Expr::Column {
            table: Some(t),
            span: s,
            ..
        } = e
            && *s == span
        {
            return Some(t);
        }
        push_children(e, &mut stack);
    }
    None
}
