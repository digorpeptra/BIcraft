//! The model's user-defined functions (TMSL/TMDL `functions`, kept in the model's unmodelled
//! properties): their signature, the validation of their definition, the checks of their call
//! sites, and the inline expansion the evaluator runs them by. The rules are those of the public
//! "DAX user-defined functions" page of the DAX reference (`docs/formats/dax-udf.md`).
//!
//! A function's stored expression is `( params ) => body`, the text after `FUNCTION Name =` in a
//! DAX query. It is parsed and validated as the query `DEFINE FUNCTION Name = <expression>
//! EVALUATE {0}`, so the query checker's rules (names, type hints, recursion, the body bound with
//! its parameters) apply, and the diagnostics are mapped back onto the expression.

use bicraft_model::SemanticModel;
use serde::Serialize;

use crate::ast::{Define, Expr};
use crate::index::Names;
use crate::udf_names::{Scoped, Site};
use crate::{Context, Diagnostic, Raw, Severity, Span, Validation};

/// Most rounds of inline expansion: a function calling a function … this deep is refused, as is an expansion that nests past
/// what an expression may ([`crate::MAX_DEPTH`]).
const MAX_ROUNDS: usize = crate::MAX_DEPTH;
/// Largest expanded text, so a chain of functions that each use a lazy parameter several times
/// cannot blow up.
const MAX_EXPANDED_BYTES: usize = 4 * 1024 * 1024;

/// Effective parameter type, after the defaults of the Learn page's table.
pub const TYPES: &[&str] = &[
    "ANYVAL",
    "SCALAR",
    "TABLE",
    "ANYREF",
    "CALENDARREF",
    "COLUMNREF",
    "MEASUREREF",
    "TABLEREF",
];
/// Scalar subtypes.
pub const SUBTYPES: &[&str] = &[
    "VARIANT", "INT64", "DECIMAL", "DOUBLE", "STRING", "DATETIME", "BOOLEAN", "NUMERIC",
];
/// Parameter passing modes.
pub const MODES: &[&str] = &["VAL", "EXPR"];

/// One parameter of a user-defined function.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UdfParam {
    pub name: String,
    /// The type hint words as written (`["SCALAR", "NUMERIC", "VAL"]`, upper case).
    pub hints: Vec<String>,
    /// Effective type: `ANYVAL` when none is written, `SCALAR` when only a subtype is.
    #[serde(rename = "type")]
    pub kind: String,
    pub subtype: Option<String>,
    /// Effective mode: `EXPR` for reference types, else `VAL` unless `EXPR` is written.
    pub mode: String,
    /// The default expression's text: the parameter is optional.
    pub default: Option<String>,
}

impl UdfParam {
    pub fn is_ref(&self) -> bool {
        self.kind.ends_with("REF")
    }

    pub fn is_lazy(&self) -> bool {
        self.mode == "EXPR"
    }

    /// The parameter as written in a signature: `name : SCALAR NUMERIC VAL = 0`.
    pub fn text(&self) -> String {
        let mut s = self.name.clone();
        if !self.hints.is_empty() {
            s.push_str(" : ");
            s.push_str(&self.hints.join(" "));
        }
        if let Some(d) = &self.default {
            s.push_str(" = ");
            s.push_str(d);
        }
        s
    }
}

/// A user-defined function's signature and body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UdfSignature {
    pub params: Vec<UdfParam>,
    pub body: String,
}

impl UdfSignature {
    /// Fewest arguments a call passes: up to the rightmost parameter without a default.
    pub fn min_args(&self) -> usize {
        self.params
            .iter()
            .rposition(|p| p.default.is_none())
            .map_or(0, |i| i.saturating_add(1))
    }
}

/// `( p1, p2 : TABLE ) => body` from parameters and a body.
pub fn compose(params: &[UdfParam], body: &str) -> String {
    let list: Vec<String> = params.iter().map(UdfParam::text).collect();
    format!("({}) => {}", list.join(", "), body.trim())
}

/// A parameter from its parts: `type`, `subtype`, `mode` (any case, each optional).
pub fn param(
    name: &str,
    kind: Option<&str>,
    subtype: Option<&str>,
    mode: Option<&str>,
    default: Option<&str>,
) -> Result<UdfParam, String> {
    let pick = |v: Option<&str>, list: &[&str], what: &str| -> Result<Option<String>, String> {
        match v.map(str::trim).filter(|v| !v.is_empty()) {
            None => Ok(None),
            Some(v) => {
                let up = v.to_ascii_uppercase();
                if list.contains(&up.as_str()) {
                    Ok(Some(up))
                } else {
                    Err(format!(
                        "parameter `{name}`: unknown {what} `{v}` (one of {})",
                        list.join(", ")
                    ))
                }
            }
        }
    };
    let kind = pick(kind, TYPES, "type")?;
    let subtype = pick(subtype, SUBTYPES, "subtype")?;
    let mode = pick(mode, MODES, "mode")?;
    let mut hints = Vec::new();
    hints.extend(kind.iter().cloned());
    hints.extend(subtype.iter().cloned());
    hints.extend(mode.iter().cloned());
    Ok(effective(name, hints, default.map(|d| d.trim().to_string())))
}

fn effective(name: &str, hints: Vec<String>, default: Option<String>) -> UdfParam {
    let written_type = hints.iter().find(|w| TYPES.contains(&w.as_str())).cloned();
    let subtype = hints.iter().find(|w| SUBTYPES.contains(&w.as_str())).cloned();
    let kind = written_type.unwrap_or_else(|| {
        if subtype.is_some() {
            "SCALAR".to_string()
        } else {
            "ANYVAL".to_string()
        }
    });
    let mode = if kind.ends_with("REF") || hints.iter().any(|w| w == "EXPR") {
        "EXPR"
    } else {
        "VAL"
    };
    UdfParam {
        name: name.to_string(),
        hints,
        kind,
        subtype,
        mode: mode.to_string(),
        default,
    }
}

/// The text of a stored function expression: a string, or a TMSL array of lines.
pub fn expression_text(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Array(lines) => Some(
            lines
                .iter()
                .map(|l| l.as_str().unwrap_or_default())
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => None,
    }
}

/// The model's user-defined function `name` (case-insensitive): its name as stored and its
/// expression text.
pub fn model_function(model: &SemanticModel, name: &str) -> Option<(String, String)> {
    model
        .extra
        .get("functions")
        .and_then(|f| f.as_array())?
        .iter()
        .find_map(|f| {
            let n = f.get("name").and_then(|n| n.as_str())?;
            if !n.eq_ignore_ascii_case(name) {
                return None;
            }
            Some((n.to_string(), f.get("expression").and_then(expression_text)?))
        })
}

/// Names of the model's user-defined functions, in model order.
pub fn model_function_names(model: &SemanticModel) -> Vec<String> {
    model
        .extra
        .get("functions")
        .and_then(|f| f.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|f| f.get("name").and_then(|n| n.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The wrapper query a function expression is parsed and validated as.
fn wrap(name: &str, expression: &str) -> (String, usize) {
    let prefix = format!("DEFINE FUNCTION {name} = ");
    let start = prefix.len();
    (format!("{prefix}{expression}\nEVALUATE {{0}}"), start)
}

/// Moves a diagnostic of the wrapper query onto the expression (offsets before it go to 0,
/// after it to its end).
fn shift(d: Diagnostic, start: usize, expression: &str) -> Diagnostic {
    let len = expression.len();
    let at = |o: usize| o.saturating_sub(start).min(len);
    Raw {
        severity: d.severity,
        code: d.code,
        message: d.message,
        span: Span {
            start: at(d.span.start),
            end: at(d.span.end),
        },
    }
    .locate(expression)
}

/// Parses a function expression `( params ) => body`.
pub fn parse_function(expression: &str) -> Result<UdfSignature, Vec<Diagnostic>> {
    let (query, start) = wrap("BicraftUdf", expression);
    let (parsed, diags) = crate::parse_query(&query);
    let errors: Vec<Diagnostic> = diags
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| shift(d, start, expression))
        .collect();
    let not_a_function = || {
        vec![
            Raw::error(
                "not-a-function",
                Span::default(),
                "a function is written `( parameters ) => body`",
            )
            .locate(expression),
        ]
    };
    let Some(q) = parsed.filter(|_| errors.is_empty()) else {
        return Err(if errors.is_empty() {
            not_a_function()
        } else {
            errors
        });
    };
    let Some(Define::Function {
        params, body_span, ..
    }) = q.defines.first()
    else {
        return Err(not_a_function());
    };
    if q.defines.len() != 1 || q.statements.len() != 1 {
        return Err(not_a_function());
    }
    let slice = |s: Span| query.get(s.start..s.end).map(|t| t.trim().to_string());
    let mut out = Vec::new();
    for p in params {
        let hints = p.hints.iter().map(|h| h.word.to_ascii_uppercase()).collect();
        let default = p.default_span.and_then(slice);
        out.push(effective(&p.name, hints, default));
    }
    let body = slice(*body_span).ok_or_else(not_a_function)?;
    Ok(UdfSignature { params: out, body })
}

/// Validates the definition of the function `name` against `model`: the name, the parameters
/// and their type hints, recursion, and the body bound with its parameters. Diagnostics are on
/// the expression text (problems with the name itself point at its start).
pub fn validate_function(name: &str, expression: &str, model: Option<&SemanticModel>) -> Validation {
    let (query, start) = wrap(name, expression);
    let v = crate::validate_query(&query, &Context { model, table: None });
    let mut diagnostics: Vec<Diagnostic> = v
        .diagnostics
        .into_iter()
        .map(|d| shift(d, start, expression))
        .collect();
    if diagnostics.is_empty()
        && let Err(e) = parse_function(expression)
    {
        diagnostics = e;
    }
    let valid = diagnostics.iter().all(|d| d.severity != Severity::Error);
    Validation {
        valid: valid && v.valid,
        diagnostics,
        result_type: None,
    }
}

/// The model functions `expression` calls (names as stored, each once).
pub fn called_functions(model: &SemanticModel, expression: &str) -> Vec<String> {
    let tokens = crate::tokenize(expression);
    let mut out: Vec<String> = Vec::new();
    for w in tokens.windows(2) {
        if let [a, b] = w
            && let (crate::TokenKind::Ident(n), crate::TokenKind::LParen) = (&a.kind, &b.kind)
            && crate::lookup_function(n).is_none()
            && let Some((name, _)) = model_function(model, n)
            && !out.iter().any(|x| x.eq_ignore_ascii_case(&name))
        {
            out.push(name);
        }
    }
    out
}

/// A cycle of calls among the model's functions through `name` (with `expression` as its
/// definition), e.g. `["A", "B", "A"]`: user-defined functions cannot be recursive.
pub fn call_cycle(model: &SemanticModel, name: &str, expression: &str) -> Option<Vec<String>> {
    // (each function read once, however many call it: two that both call the next two, down a few tens of levels,
    // have billions of paths)
    let mut met: std::collections::HashSet<String> = [name.to_lowercase()].into();
    let next = |text: &str| called_functions(model, text).into_iter();
    let mut path = vec![(name.to_string(), next(expression))];
    while let Some((_, calls)) = path.last_mut() {
        let Some(callee) = calls.next() else {
            path.pop();
            continue;
        };
        if callee.eq_ignore_ascii_case(name) {
            let mut cycle: Vec<String> = path.into_iter().map(|(n, _)| n).collect();
            cycle.push(name.to_string());
            return Some(cycle);
        }
        if met.insert(callee.to_lowercase())
            && let Some((_, text)) = model_function(model, &callee)
        {
            path.push((callee, next(&text)));
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------
// Call sites (the binder)
// ---------------------------------------------------------------------------------------------

/// Checks a call of the model function `name`: the argument count, and the argument kinds the
/// type hints rule out (a table for a scalar, a scalar for a table). A reference parameter
/// (`ColumnRef`, `MeasureRef`, `TableRef`, `CalendarRef`, `AnyRef`) takes a reference of its kind
/// written as such, never an expression: its argument is inlined into the body as written.
/// Arguments of untyped (`AnyVal`) parameters and names that do not resolve (reported by the
/// binder) are not checked; a variable is refused where a column, a measure, a table or a calendar
/// is declared, since it holds a value.
pub(crate) fn check_call(
    names: Names<'_>,
    name: &str,
    args: &[Option<Expr>],
    span: Span,
    is_var: &dyn Fn(&str) -> bool,
    diags: &mut Vec<Raw>,
) {
    let Some((stored, text)) = model_function(names.model(), name) else {
        return;
    };
    let Ok(sig) = parse_function(&text) else {
        // the function's own definition is reported where it is defined
        return;
    };
    check_args(names, &stored, &sig, args, span, is_var, &|_| false, diags);
}

/// [`check_call`] against a signature at hand (a model function's, or a query's `DEFINE
/// FUNCTION`).
///
/// The reference page says an `expr` argument is checked where the body names the parameter, and
/// that one the body never names is not evaluated: such an argument gets a warning, not an error.
/// A parameter whose argument is left out is checked on its default expression, which the page
/// says is typed only when it is used. `skip` tells the arguments checked elsewhere.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_args(
    names: Names<'_>,
    stored: &str,
    sig: &UdfSignature,
    args: &[Option<Expr>],
    span: Span,
    is_var: &dyn Fn(&str) -> bool,
    skip: &dyn Fn(&Expr) -> bool,
    diags: &mut Vec<Raw>,
) {
    let (min, max, argc) = (sig.min_args(), sig.params.len(), args.len());
    if argc < min || argc > max {
        let expected = if min == max {
            format!("{max}")
        } else {
            format!("{min} to {max}")
        };
        diags.push(Raw::error(
            "wrong-argument-count",
            span,
            format!("{stored} takes {expected} argument(s), got {argc}"),
        ));
        return;
    }
    for (i, p) in sig.params.iter().enumerate() {
        let (problem, at) = match (args.get(i).and_then(Option::as_ref), &p.default) {
            (Some(a), _) if skip(a) => continue,
            (Some(a), _) => (argument_problem(names, p, a, is_var), a.span()),
            (None, Some(d)) => {
                let (Some(d), _) = crate::parse_expression(d) else {
                    continue;
                };
                let problem = argument_problem(names, p, &d, &|_| false)
                    .map(|m| format!("{m}: its default expression is used here"));
                (problem, span)
            }
            (None, None) if p.is_ref() => (
                Some("needs an argument: it has no default expression".to_string()),
                span,
            ),
            (None, None) => continue,
        };
        let Some(problem) = problem else { continue };
        let message = format!("{stored}: parameter `{}` ({}) {problem}", p.name, p.hints_label());
        diags.push(if p.is_lazy() && !names_param(&sig.body, &p.name) {
            Raw::warning(
                "argument-type",
                at,
                format!("{message} (not an error: the function never uses the parameter)"),
            )
        } else {
            Raw::error("argument-type", at, message)
        });
    }
}

/// Whether the DAX `body` names the parameter `name` (alone, quoted or qualifying a column) where no
/// variable of the body hides it.
fn names_param(body: &str, name: &str) -> bool {
    let (Some(body), _) = crate::parse_expression(body) else {
        // reported where the function is defined
        return true;
    };
    let mut found = false;
    Scoped::default().walk(&body, &mut |_, site| {
        if let Site::Name {
            name: n, var: None, ..
        }
        | Site::Qualifier {
            name: n, var: None, ..
        } = site
        {
            found |= n.eq_ignore_ascii_case(name);
        }
    });
    found
}

/// The signature a query's `DEFINE FUNCTION` declares; `slice` gives the text of a span.
pub(crate) fn defined_signature(
    params: &[crate::ast::FunctionParam],
    body: &str,
    slice: &dyn Fn(Span) -> String,
) -> UdfSignature {
    UdfSignature {
        params: params
            .iter()
            .map(|p| {
                let hints = p.hints.iter().map(|h| h.word.to_ascii_uppercase()).collect();
                effective(&p.name, hints, p.default_span.map(slice))
            })
            .collect(),
        body: body.to_string(),
    }
}

/// Why the parameter `from` of a function cannot be passed on, by its name, to the parameter `to`
/// of another: a reference parameter takes a reference of its kind, which a parameter evaluated
/// before the call (`val`) no longer is. A lazy value or `AnyRef` may be any reference: not
/// checked.
pub(crate) fn passing_problem(from: &UdfParam, to: &UdfParam) -> Option<String> {
    if !to.is_ref() {
        return None;
    }
    if !from.is_lazy() {
        return Some(format!(
            "takes a reference, not the value of parameter `{}` ({})",
            from.name,
            from.hints_label()
        ));
    }
    (from.is_ref() && from.kind != to.kind && from.kind != "ANYREF" && to.kind != "ANYREF").then(|| {
        format!(
            "does not take the reference of parameter `{}` ({})",
            from.name,
            from.hints_label()
        )
    })
}

impl UdfParam {
    pub(crate) fn hints_label(&self) -> String {
        match &self.subtype {
            Some(s) => format!("{} {s} {}", self.kind, self.mode),
            None => format!("{} {}", self.kind, self.mode),
        }
    }
}

/// What an argument is, as far as its syntax and the model tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arg {
    Literal,
    Scalar,
    Table,
    TableName,
    Calendar,
    Column,
    Measure,
    /// An expression (a call, `VAR … RETURN`, a row) whose shape the syntax does not tell: never
    /// a reference.
    Expression,
    Variable,
    /// A name that does not resolve.
    Unknown,
}

impl Arg {
    fn what(self) -> &'static str {
        match self {
            Arg::Literal => "a value",
            Arg::Scalar => "a scalar expression",
            Arg::Table => "a table expression",
            Arg::TableName => "a table",
            Arg::Calendar => "a calendar",
            Arg::Column => "a column",
            Arg::Measure => "a measure",
            Arg::Expression => "an expression",
            Arg::Variable => "a variable, which holds a value",
            Arg::Unknown => "an unresolved name",
        }
    }
}

fn classify(names: Names<'_>, a: &Expr, is_var: &dyn Fn(&str) -> bool) -> Arg {
    match a {
        Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => Arg::Literal,
        Expr::Unary { .. } | Expr::Binary { .. } | Expr::Chain { .. } => Arg::Scalar,
        Expr::TableCtor { .. } => Arg::Table,
        Expr::Name { name, .. } => {
            if is_var(name) {
                Arg::Variable
            } else if names.table(name).is_some() {
                Arg::TableName
            } else if crate::binder::model_calendar(names.model(), name) {
                Arg::Calendar
            } else {
                Arg::Unknown
            }
        }
        Expr::Column { table, name, .. } => {
            if table.as_deref().is_some_and(is_var) {
                return Arg::Unknown;
            }
            let measure = match table {
                Some(t) => names
                    .table_at(t)
                    .and_then(|tt| names.measure_of(tt, name))
                    .is_some(),
                None => names.measure(name).is_some(),
            };
            let column = match table {
                Some(t) => names
                    .table_at(t)
                    .and_then(|tt| names.column_of(tt, name))
                    .is_some(),
                None => names.any_column(name).is_some(),
            };
            match (column, measure) {
                (true, _) => Arg::Column,
                (false, true) => Arg::Measure,
                _ => Arg::Unknown,
            }
        }
        Expr::Call { name, .. } => match crate::signature(name).map(|s| &s.returns) {
            Some(crate::types::Returns::Fixed(crate::types::ValueType::Table)) => Arg::Table,
            Some(crate::types::Returns::Fixed(crate::types::ValueType::Scalar(_))) => Arg::Scalar,
            _ => Arg::Expression,
        },
        Expr::Var { .. } | Expr::Tuple { .. } => Arg::Expression,
    }
}

fn argument_problem(
    names: Names<'_>,
    p: &UdfParam,
    a: &Expr,
    is_var: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let arg = classify(names, a, is_var);
    let (accepted, takes): (&[Arg], &str) = match p.kind.as_str() {
        "SCALAR" => {
            return matches!(arg, Arg::Table | Arg::TableName)
                .then(|| "takes a scalar, not a table".to_string());
        }
        "TABLE" => {
            return matches!(arg, Arg::Literal | Arg::Scalar | Arg::Column | Arg::Measure)
                .then(|| "takes a table, not a scalar".to_string());
        }
        "COLUMNREF" => (&[Arg::Column], "a column reference such as 'Table'[Column]"),
        "MEASUREREF" => (&[Arg::Measure], "a measure reference such as [Measure]"),
        "TABLEREF" => (
            &[Arg::TableName],
            "a table reference: a table's name such as 'Table'",
        ),
        "CALENDARREF" => (
            &[Arg::Calendar],
            "a calendar reference: the name of a calendar of the model",
        ),
        // what a variable names may be passed on as any reference: not settled, so not refused
        "ANYREF" => (
            &[
                Arg::Column,
                Arg::Measure,
                Arg::TableName,
                Arg::Calendar,
                Arg::Variable,
            ],
            "a reference to a column, a measure, a table or a calendar",
        ),
        _ => return None,
    };
    (arg != Arg::Unknown && !accepted.contains(&arg)).then(|| format!("takes {takes}, not {}", arg.what()))
}

// ---------------------------------------------------------------------------------------------
// Inline expansion (the evaluator)
// ---------------------------------------------------------------------------------------------

/// `text` with every call of a model function replaced by its body: a `val` parameter becomes a
/// variable bound to the argument (evaluated once, in the caller's contexts), an `expr` parameter
/// is replaced by the argument's text (evaluated where the body uses it, in the body's filter
/// context), a missing argument by the default expression or `BLANK()`. `Ok(None)`: the text
/// calls no model function. `Err`: a call does not match its function, or the expansion does not
/// end (recursion) or grows too large.
pub fn inline_calls(text: &str, model: &SemanticModel) -> Result<Option<String>, String> {
    if model_function_names(model).is_empty() {
        return Ok(None);
    }
    let mut cur = text.to_string();
    let mut counter = 0usize;
    for round in 0..MAX_ROUNDS {
        if let Some(renamed) = free_captured(&cur, model, round) {
            cur = renamed;
        }
        let (parsed, diags) = crate::parse_expression(&cur);
        let Some(expr) = parsed else {
            let why = diags.iter().find(|d| d.severity == Severity::Error);
            return match why {
                _ if round == 0 => Ok(None),
                Some(d) => Err(format!(
                    "the expansion of the user-defined functions, {round} levels deep, does not parse: {}",
                    d.message
                )),
                None => Err("the expansion of a user-defined function does not parse".into()),
            };
        };
        let mut calls: Vec<(&str, &[Option<Expr>], Span)> = Vec::new();
        let mut stack = vec![&expr];
        while let Some(e) = stack.pop() {
            if let Expr::Call { name, args, span, .. } = e
                && crate::lookup_function(name).is_none()
                && model_function(model, name).is_some()
            {
                calls.push((name, args, *span));
                continue;
            }
            crate::query::push_children(e, &mut stack);
        }
        if calls.is_empty() {
            return Ok((round > 0).then_some(cur));
        }
        calls.sort_by_key(|c| c.2.start);
        let mut out = String::with_capacity(cur.len());
        let mut at = 0usize;
        for (name, args, span) in calls {
            if span.start < at {
                continue;
            }
            out.push_str(cur.get(at..span.start).unwrap_or_default());
            counter = counter.saturating_add(1);
            out.push_str(&expand(model, &cur, name, args, counter)?);
            at = span.end;
        }
        out.push_str(cur.get(at..).unwrap_or_default());
        if out.len() > MAX_EXPANDED_BYTES {
            return Err("the expansion of the user-defined functions is too large".into());
        }
        cur = out;
    }
    Err(format!(
        "user-defined functions call each other more than {MAX_ROUNDS} levels deep (recursion is not allowed)"
    ))
}

fn expand(
    model: &SemanticModel,
    text: &str,
    name: &str,
    args: &[Option<Expr>],
    k: usize,
) -> Result<String, String> {
    let (stored, def) = model_function(model, name).ok_or_else(|| format!("unknown function {name}"))?;
    let sig = parse_function(&def).map_err(|d| {
        let first = d.first().map(|d| d.message.clone()).unwrap_or_default();
        format!("function {stored} does not parse: {first}")
    })?;
    let (min, max) = (sig.min_args(), sig.params.len());
    if args.len() < min || args.len() > max {
        return Err(format!(
            "{stored} takes {min} to {max} argument(s), got {}",
            args.len()
        ));
    }
    let arg_text = |a: &Expr| {
        let s = a.span();
        text.get(s.start..s.end).unwrap_or_default().to_string()
    };
    let (Some(body), _) = crate::parse_expression(&sig.body) else {
        return Err(format!("the body of function {stored} does not parse"));
    };
    // what each parameter stands for in the body, and the variables of the `val` ones; the
    // defaults last, since one may read the parameters without a default
    let mut bindings = Vec::new();
    let mut stands: Vec<Stand> = Vec::new();
    let given = |i: usize| args.get(i).and_then(Option::as_ref);
    let defaulted = |i: usize, p: &UdfParam| given(i).is_none() && p.default.is_some();
    let ordered = || sig.params.iter().enumerate();
    let first = ordered().filter(|(i, p)| !defaulted(*i, p));
    let last = ordered().filter(|(i, p)| defaulted(*i, p));
    for (i, p) in first.chain(last) {
        let (value, simple) = match (given(i), &p.default) {
            (Some(a), _) => (
                arg_text(a),
                matches!(a, Expr::Column { .. } | Expr::Name { .. } | Expr::Call { .. }),
            ),
            (None, Some(d)) => {
                let (Some(e), _) = crate::parse_expression(d) else {
                    return Err(format!(
                        "a default expression of function {stored} does not parse"
                    ));
                };
                let required: Vec<&Stand> = stands.iter().filter(|s| s.required).collect();
                (substitute(model, d, &e, &required, k), false)
            }
            (None, None) => ("BLANK()".to_string(), true),
        };
        let required = p.default.is_none();
        let name = p.name.clone();
        stands.push(if p.is_lazy() {
            Stand {
                name,
                text: value,
                simple,
                required,
            }
        } else {
            let var = format!("__udf{k}_{i}");
            bindings.push(format!("VAR {var} = ({value})"));
            Stand {
                name,
                text: var,
                simple: true,
                required,
            }
        });
    }
    let new_body = substitute(model, &sig.body, &body, &stands.iter().collect::<Vec<_>>(), k);
    Ok(if bindings.is_empty() {
        format!("({new_body})")
    } else {
        format!("({}\nRETURN ({new_body}))", bindings.join("\n"))
    })
}

/// What a parameter stands for in the expansion of a call.
struct Stand {
    name: String,
    /// The variable of a `val` parameter, or the text of an `expr` one.
    text: String,
    /// `text` needs no parentheses in an expression.
    simple: bool,
    /// The parameter has no default expression.
    required: bool,
}

/// `text`, whose tree is `e`, with the parameters `stands` replaced where no variable of `e` hides
/// them. A variable of `e` whose name one of the inserted texts reads is renamed `__udf{k}_v{n}`:
/// that text means the caller's name.
fn substitute(model: &SemanticModel, text: &str, e: &Expr, stands: &[&Stand], k: usize) -> String {
    let find = |n: &str| stands.iter().find(|s| s.name.eq_ignore_ascii_case(n));
    let mut names = Scoped::default();
    let mut edits: Vec<(Span, String)> = Vec::new();
    let mut reads: Vec<(Span, usize)> = Vec::new();
    let mut inserted = std::collections::HashSet::new();
    names.walk(e, &mut |_, site| match site {
        Site::Name {
            span, var: Some(v), ..
        } => reads.push((span, v)),
        Site::Name {
            name,
            span,
            var: None,
        } => {
            if let Some(s) = find(name) {
                inserted.insert(s.name.as_str());
                edits.push((
                    span,
                    if s.simple {
                        s.text.clone()
                    } else {
                        format!("({})", s.text)
                    },
                ));
            }
        }
        Site::Qualifier {
            name,
            span,
            var: None,
        } if model.table(name).is_none() => {
            if let Some(s) = find(name) {
                inserted.insert(s.name.as_str());
                edits.push((span, s.text.clone()));
            }
        }
        Site::Qualifier { .. } | Site::Call { .. } => {}
    });
    let read: std::collections::HashSet<String> = stands
        .iter()
        .filter(|s| inserted.contains(s.name.as_str()))
        .flat_map(|s| crate::tokenize(&s.text))
        .filter_map(|t| match t.kind {
            crate::TokenKind::Ident(n) | crate::TokenKind::QuotedTable(n) => Some(n.to_ascii_uppercase()),
            _ => None,
        })
        .collect();
    let clash = |i: usize| {
        names
            .bound
            .get(i)
            .is_some_and(|b| read.contains(&b.name.to_ascii_uppercase()))
    };
    for (i, b) in names.bound.iter().enumerate().filter(|(i, _)| clash(*i)) {
        edits.push((b.name_span, format!("__udf{k}_v{i}")));
    }
    edits.extend(
        reads
            .into_iter()
            .filter(|(_, v)| clash(*v))
            .map(|(s, v)| (s, format!("__udf{k}_v{v}"))),
    );
    splice(text, edits)
}

/// `text` with each span of `edits` replaced.
fn splice(text: &str, mut edits: Vec<(Span, String)>) -> String {
    edits.sort_by_key(|(s, _)| s.start);
    let mut out = String::with_capacity(text.len());
    let mut at = 0usize;
    for (s, t) in edits {
        if s.start < at {
            continue;
        }
        out.push_str(text.get(at..s.start).unwrap_or_default());
        out.push_str(&t);
        at = s.end;
    }
    out.push_str(text.get(at..).unwrap_or_default());
    out
}

/// `text` with every variable renamed `__udfv{round}_{name}` that would hide, at the call of a
/// model function, a table or calendar its definition names: a function's body means the model's
/// objects, not the variables of its caller. `None`: no variable does.
fn free_captured(text: &str, model: &SemanticModel, round: usize) -> Option<String> {
    let (expr, _) = crate::parse_expression(text);
    let expr = expr?;
    let mut names = Scoped::default();
    let mut reads: Vec<(Span, usize)> = Vec::new();
    let mut captured = std::collections::HashSet::new();
    let mut free: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    names.walk(&expr, &mut |scoped, site| match site {
        Site::Name {
            span, var: Some(v), ..
        } => reads.push((span, v)),
        Site::Call { name } if !scoped.scope.is_empty() && crate::lookup_function(name).is_none() => {
            let own = free
                .entry(name.to_ascii_uppercase())
                .or_insert_with(|| free_names(model, name));
            captured.extend(own.iter().filter_map(|n| scoped.var(n)));
        }
        _ => {}
    });
    if captured.is_empty() {
        return None;
    }
    let new = |i: usize| {
        let name = names.bound.get(i).map_or("", |b| b.name);
        format!("__udfv{round}_{name}")
    };
    let mut edits: Vec<(Span, String)> = captured
        .iter()
        .filter_map(|i| Some((names.bound.get(*i)?.name_span, new(*i))))
        .collect();
    edits.extend(
        reads
            .into_iter()
            .filter(|(_, v)| captured.contains(v))
            .map(|(s, v)| (s, new(v))),
    );
    Some(splice(text, edits))
}

/// Of `names`, the variables a query defines, those that would hide from a model function a table or
/// calendar its definition names ([`free_captured`] sees those of one expression).
pub fn hidden_from_functions<'n>(names: &[&'n str], model: &SemanticModel) -> Vec<&'n str> {
    let free: Vec<String> = model_function_names(model)
        .iter()
        .flat_map(|f| free_names(model, f))
        .collect();
    let read = |n: &&str| free.iter().any(|x| x.eq_ignore_ascii_case(n));
    names.iter().copied().filter(read).collect()
}

/// `text` with the names of `names` it reads, unless a variable of its own has them, each followed by
/// `suffix`; `None`: it reads none.
pub fn rename_free(text: &str, names: &[&str], suffix: &str) -> Option<String> {
    let (e, _) = crate::parse_expression(text);
    let mut edits: Vec<(Span, String)> = Vec::new();
    Scoped::default().walk(&e?, &mut |_, site| {
        if let Site::Name {
            name,
            span,
            var: None,
        } = site
            && names.iter().any(|n| n.eq_ignore_ascii_case(name))
        {
            edits.push((span, format!("{name}{suffix}")));
        }
    });
    (!edits.is_empty()).then(|| splice(text, edits))
}

/// The names the definition of the model function `name` reads that are neither its parameters nor
/// variables of its own.
fn free_names(model: &SemanticModel, name: &str) -> Vec<String> {
    let Some(sig) = model_function(model, name).and_then(|(_, def)| parse_function(&def).ok()) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    let texts = sig.params.iter().filter_map(|p| p.default.as_deref());
    for text in texts.chain([sig.body.as_str()]) {
        let (Some(e), _) = crate::parse_expression(text) else {
            continue;
        };
        Scoped::default().walk(&e, &mut |_, site| {
            if let Site::Name { name, var: None, .. } = site
                && !sig.params.iter().any(|p| p.name.eq_ignore_ascii_case(name))
                && !out.iter().any(|n| n.eq_ignore_ascii_case(name))
            {
                out.push(name.to_string());
            }
        });
    }
    out
}
