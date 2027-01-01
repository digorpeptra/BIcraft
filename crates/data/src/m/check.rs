//! Static checks of M expressions without evaluating them (`m.validate`, `model.validate`): the
//! syntax, and the names an expression uses that it does not define itself (its free names:
//! other queries, parameters, library functions). Nothing is evaluated, so external sources are
//! fine.
//!
//! Scoping follows the M specification: the variables of a `let` are in scope in all its
//! variable expressions and its body, the fields of a record expression in all its field
//! expressions, function parameters in the body, `each` defines `_`, and `catch` its parameter.
//! A plain name in the initializer of the variable or field of that name does not see it (it
//! reads the enclosing scope; `@name` does see it), as the evaluator and Power BI Desktop do.

use std::collections::HashMap;
use std::rc::Rc;

use super::ast::{BinOp, Expr, Handler, ListItem, Param, TypeExpr, UnOp};
use super::parser::{IdentAt, parse_with_idents};
use super::value::Value;
use crate::{Error, Limits};

/// Stack size of the analysis thread (dropping a deep tree recurses).
const CHECK_STACK: usize = 256 << 20;

/// A syntax error, 1-based position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

/// A name the expression uses but does not define. The position is that of the reference
/// (`None` for the implicit `_` of a `[field]` access outside `each`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub name: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
    /// Byte range of the identifier as written (`#"quoted"` included), for rewrites.
    pub span: Option<(usize, usize)>,
}

/// A call of a name the expression does not define.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub function: Reference,
    /// How many arguments it is given.
    pub arguments: usize,
}

/// One parameter of a function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub name: String,
    /// Its declared type (`text`, `number`…; `any` when it has none).
    pub ty: &'static str,
}

/// A comparison of something with a name the expression does not define, alone or given to a function
/// (`[Day] < RangeEnd`, `[Key] >= ToKey(RangeStart)`): what is compared is `above` or under the name, or equal to it too.
/// Under a `not`, it is none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compared {
    pub name: String,
    pub above: bool,
    pub or_equal: bool,
}

/// What [`analyze`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Analysis {
    /// The first syntax error (the rest of the expression is then not checked).
    pub syntax: Option<SyntaxError>,
    /// Free names in source order, every occurrence.
    pub references: Vec<Reference>,
    /// The calls of free names, in no set order.
    pub calls: Vec<Call>,
    /// The comparisons with free names, in no set order.
    pub compared: Vec<Compared>,
    /// The variable names of the outermost `let` (Power Query's steps), in order.
    pub steps: Vec<String>,
    /// The kind of value the expression evaluates to when it can be told from its text without
    /// evaluating it (`Table`, `Text`, `Number`, `Logical`, `Date`, `DateTime`, `Time`,
    /// `Duration`, `List`, `Record`, `Function`), as Power BI Desktop names it in the
    /// `PBI_ResultType` annotation.
    pub result_type: Option<&'static str>,
    /// The parameters, in order, when the expression's value is a function written in its text
    /// (`result_type` is then `Function`).
    pub parameters: Option<Vec<Parameter>>,
    /// The columns the query declares a date/time type for (typed `#table`,
    /// `Table.TransformColumnTypes`, typed `Table.AddColumn`), last declaration winning.
    pub date_kinds: Vec<(String, crate::DateKind)>,
    /// The text literals (`"Email"`), every occurrence, in no set order.
    pub texts: Vec<String>,
    /// The field names written: field accesses (`[Email]`, `x[Email]`), projections
    /// (`x[[Email]]`), record fields (`[Email = 1]`) and record type fields
    /// (`type [Email = text]`), every occurrence, in no set order. A `let` variable (a step) or
    /// a function parameter is not one.
    pub fields: Vec<String>,
    /// The variable names a `let` defines (steps, at any depth) and the parameter names of
    /// functions (`each` included, as `_`) and of `catch`, every occurrence, in no set order.
    pub names: Vec<String>,
    /// The comments (`// …`, `/* … */`) in source order, with their delimiters (the comments
    /// between two tokens as one entry).
    pub comments: Vec<String>,
}

/// Analyzes several expressions on one thread with a large stack.
pub fn analyze_all(expressions: Vec<String>, limits: &Limits) -> Vec<Analysis> {
    let limits = *limits;
    let n = expressions.len();
    let handle = std::thread::Builder::new()
        .name("bicraft-m-check".into())
        .stack_size(CHECK_STACK)
        .spawn(move || {
            expressions
                .iter()
                .map(|e| analyze_here(e, &limits))
                .collect::<Vec<_>>()
        });
    let failed = |message: String| {
        (0..n)
            .map(|_| Analysis {
                syntax: Some(SyntaxError {
                    line: 1,
                    column: 1,
                    message: message.clone(),
                }),
                ..Analysis::default()
            })
            .collect()
    };
    match handle {
        Ok(h) => h
            .join()
            .unwrap_or_else(|_| failed("the M check was aborted".into())),
        Err(e) => failed(format!("could not start the M check thread: {e}")),
    }
}

/// Analyzes one expression (see [`analyze_all`]).
pub fn analyze(expression: &str, limits: &Limits) -> Analysis {
    analyze_all(vec![expression.to_string()], limits)
        .into_iter()
        .next()
        .unwrap_or_default()
}

fn analyze_here(expression: &str, limits: &Limits) -> Analysis {
    if let Err(Error::LimitExceeded(m)) = limits.check_bytes(expression.len(), "M expression") {
        return Analysis {
            syntax: Some(SyntaxError {
                line: 1,
                column: 1,
                message: m,
            }),
            ..Analysis::default()
        };
    }
    let (tree, idents) = match parse_with_idents(expression, limits) {
        Ok(x) => x,
        Err(e) => {
            let (line, column, message) = match e {
                Error::Syntax {
                    line,
                    column,
                    message,
                    ..
                } => (line, column, message),
                other => (1, 1, other.to_string()),
            };
            return Analysis {
                syntax: Some(SyntaxError {
                    line,
                    column,
                    message,
                }),
                ..Analysis::default()
            };
        }
    };
    let at: HashMap<usize, &IdentAt> = idents.iter().map(|i| (key(&i.name), i)).collect();
    let Walked {
        mut references,
        calls,
        compared,
        texts,
        fields,
        names,
    } = free_names(&tree, &at);
    references.sort_by_key(|r| r.span.map_or(usize::MAX, |s| s.0));
    let steps = match &tree {
        Expr::Let(bindings, _) => bindings.iter().map(|(n, _)| n.to_string()).collect(),
        _ => Vec::new(),
    };
    Analysis {
        syntax: None,
        references,
        calls,
        compared,
        steps,
        result_type: result_type(&tree),
        parameters: match result(&tree) {
            Expr::Func(params, _) => Some(
                params
                    .iter()
                    .map(|p| Parameter {
                        name: p.name.to_string(),
                        ty: p.ty.as_ref().map_or("any", |t| t.name()),
                    })
                    .collect(),
            ),
            _ => None,
        },
        date_kinds: super::coltypes::date_kinds(&tree),
        texts,
        fields,
        names,
        comments: comments(expression, limits),
    }
}

fn key(name: &Rc<str>) -> usize {
    Rc::as_ptr(name).cast::<u8>() as usize
}

enum Work<'a> {
    Expr(&'a Expr),
    Type(&'a TypeExpr),
    /// Enters a scope: function parameters.
    Enter(&'a Rc<Vec<Param>>),
    /// Leaves a scope: drop names down to this length.
    Pop(usize),
    /// Hides the scope entry at this index from plain references: the let variable or record
    /// field whose initializer is visited next ([`Expr::HidesOwnName`]).
    Hide(usize),
    /// Shows the entry [`Work::Hide`] hid last again.
    Unhide,
    /// Leaves the operand of a `not`: whether it was under another.
    Negated(bool),
}

/// What [`free_names`] collects in one walk.
#[derive(Default)]
struct Walked {
    references: Vec<Reference>,
    calls: Vec<Call>,
    compared: Vec<Compared>,
    texts: Vec<String>,
    fields: Vec<String>,
    names: Vec<String>,
}

/// The name that `e` is, or is a function of alone.
fn name_alone(e: &Expr) -> Option<&Rc<str>> {
    let mut e = e;
    loop {
        match e {
            Expr::Ident(n) => return Some(n),
            Expr::Call(_, args) => match args.as_slice() {
                [one] => e = one,
                _ => return None,
            },
            _ => return None,
        }
    }
}

/// The comparison `a op b`, as its two sides say it, where one is a name alone that `bound` does not hold for.
fn compared(op: BinOp, a: &Expr, b: &Expr, bound: &dyn Fn(&Rc<str>) -> bool) -> Vec<Compared> {
    let (above, or_equal) = match op {
        BinOp::Lt => (false, false),
        BinOp::Le => (false, true),
        BinOp::Gt => (true, false),
        BinOp::Ge => (true, true),
        _ => return Vec::new(),
    };
    let of = |side: &Expr, above: bool| {
        name_alone(side).filter(|n| !bound(n)).map(|n| Compared {
            name: n.to_string(),
            above,
            or_equal,
        })
    };
    of(b, above).into_iter().chain(of(a, !above)).collect()
}

/// The free names of the parsed expression `tree` in source order, placed by `idents` (as
/// [`parse_with_idents`] returns them; without one, a reference has no position).
pub(crate) fn free_references(tree: &Expr, idents: &[IdentAt]) -> Vec<Reference> {
    let at: HashMap<usize, &IdentAt> = idents.iter().map(|i| (key(&i.name), i)).collect();
    let mut references = free_names(tree, &at).references;
    references.sort_by_key(|r| r.span.map_or(usize::MAX, |s| s.0));
    references
}

/// The comments of `src` (which parsed): what lies between its tokens besides white space.
fn comments(src: &str, limits: &Limits) -> Vec<String> {
    let Ok(tokens) = super::lexer::tokenize(src, limits) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut at = 0usize;
    for t in &tokens {
        let gap = src.get(at..t.start).unwrap_or_default().trim();
        if !gap.is_empty() {
            out.push(gap.to_string());
        }
        at = t.end.max(at);
    }
    let tail = src.get(at..).unwrap_or_default().trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

/// The free names of `tree`, its text literals, the field names it writes and the names it
/// defines, walked with an explicit stack (no recursion).
fn free_names(tree: &Expr, at: &HashMap<usize, &IdentAt>) -> Walked {
    let mut found = Walked::default();
    let mut scope: Vec<Rc<str>> = Vec::new();
    // scope entries a plain reference skips (the M specification's exclusive references)
    let mut hidden: Vec<usize> = Vec::new();
    let mut negated = false;
    let mut stack = vec![Work::Expr(tree)];
    // Children are pushed in reverse so they are visited in source order.
    while let Some(w) = stack.pop() {
        let e = match w {
            Work::Pop(n) => {
                scope.truncate(n);
                continue;
            }
            Work::Hide(i) => {
                hidden.push(i);
                continue;
            }
            Work::Unhide => {
                hidden.pop();
                continue;
            }
            Work::Negated(was) => {
                negated = was;
                continue;
            }
            Work::Enter(params) => {
                scope.extend(params.iter().map(|p| p.name.clone()));
                found.names.extend(params.iter().map(|p| p.name.to_string()));
                continue;
            }
            Work::Type(t) => {
                match t {
                    TypeExpr::Prim(_) => {}
                    TypeExpr::Nullable(x) | TypeExpr::List(x) | TypeExpr::Table(x) => {
                        stack.push(Work::Type(x));
                    }
                    TypeExpr::Record(fields, _) => {
                        for (n, x, _) in fields.iter().rev() {
                            found.fields.push(n.to_string());
                            stack.push(Work::Type(x));
                        }
                    }
                    TypeExpr::Function(params, returns) => {
                        stack.push(Work::Type(returns));
                        stack.push(Work::Type(params));
                    }
                    TypeExpr::Expr(x) => stack.push(Work::Expr(x)),
                }
                continue;
            }
            Work::Expr(e) => e,
        };
        match e {
            Expr::Const(Value::Text(t)) => found.texts.push(t.to_string()),
            Expr::Const(_) | Expr::NotImplemented | Expr::StepCycle => {}
            Expr::Ident(name) | Expr::Inclusive(name) => {
                let inclusive = matches!(e, Expr::Inclusive(_));
                if !bound(&scope, &hidden, name, inclusive) {
                    found.references.push(reference(name, at));
                }
            }
            Expr::Let(bindings, body) => {
                let base = scope.len();
                stack.push(Work::Pop(base));
                scope.extend(bindings.iter().map(|(n, _)| n.clone()));
                found.names.extend(bindings.iter().map(|(n, _)| n.to_string()));
                stack.push(Work::Expr(body));
                push_initializers(&mut stack, bindings, base);
            }
            Expr::Record(bindings) => {
                let base = scope.len();
                stack.push(Work::Pop(base));
                scope.extend(bindings.iter().map(|(n, _)| n.clone()));
                found.fields.extend(bindings.iter().map(|(n, _)| n.to_string()));
                push_initializers(&mut stack, bindings, base);
            }
            Expr::Func(params, body) => {
                stack.push(Work::Pop(scope.len()));
                scope.extend(params.iter().map(|p| p.name.clone()));
                found.names.extend(params.iter().map(|p| p.name.to_string()));
                stack.push(Work::Expr(body));
            }
            Expr::If(c, t, f) => {
                stack.push(Work::Expr(f));
                stack.push(Work::Expr(t));
                stack.push(Work::Expr(c));
            }
            Expr::Call(f, args) => {
                if let Expr::Ident(name) = &**f
                    && !bound(&scope, &hidden, name, false)
                {
                    found.calls.push(Call {
                        function: reference(name, at),
                        arguments: args.len(),
                    });
                }
                for a in args.iter().rev() {
                    stack.push(Work::Expr(a));
                }
                stack.push(Work::Expr(f));
            }
            Expr::Field(x, name, _) => {
                found.fields.push(name.to_string());
                stack.push(Work::Expr(x));
            }
            Expr::Project(x, names, _) => {
                found.fields.extend(names.iter().map(|n| n.to_string()));
                stack.push(Work::Expr(x));
            }
            Expr::Item(x, i, _) => {
                stack.push(Work::Expr(i));
                stack.push(Work::Expr(x));
            }
            Expr::List(items) => {
                for item in items.iter().rev() {
                    match item {
                        ListItem::One(x) => stack.push(Work::Expr(x)),
                        ListItem::Range(a, b) => {
                            stack.push(Work::Expr(b));
                            stack.push(Work::Expr(a));
                        }
                    }
                }
            }
            Expr::Unary(UnOp::Not, x) => {
                stack.push(Work::Negated(negated));
                negated = true;
                stack.push(Work::Expr(x));
            }
            Expr::Unary(_, x) | Expr::Error(x) | Expr::HidesOwnName(x) => stack.push(Work::Expr(x)),
            Expr::Binary(op, a, b) => {
                if !negated {
                    let of = compared(*op, a, b, &|n| bound(&scope, &hidden, n, false));
                    found.compared.extend(of);
                }
                stack.push(Work::Expr(b));
                stack.push(Work::Expr(a));
            }
            Expr::Meta(a, b) => {
                stack.push(Work::Expr(b));
                stack.push(Work::Expr(a));
            }
            Expr::Is(x, t) | Expr::As(x, t) => {
                stack.push(Work::Type(t));
                stack.push(Work::Expr(x));
            }
            Expr::Type(t) => stack.push(Work::Type(t)),
            Expr::Try(x, handler) => {
                match handler {
                    Handler::None => {}
                    Handler::Otherwise(h) => stack.push(Work::Expr(h)),
                    Handler::Catch(params, body) => {
                        // The parameter is in scope in the handler only, entered once the
                        // protected expression (visited first) left the scope as it was.
                        stack.push(Work::Pop(scope.len()));
                        stack.push(Work::Expr(body));
                        stack.push(Work::Enter(params));
                    }
                }
                stack.push(Work::Expr(x));
            }
        }
    }
    found
}

/// Whether `name` is a name of `scope`, the `hidden` entries left out unless `inclusive`.
fn bound(scope: &[Rc<str>], hidden: &[usize], name: &Rc<str>, inclusive: bool) -> bool {
    scope
        .iter()
        .enumerate()
        .any(|(i, s)| **s == **name && (inclusive || !hidden.contains(&i)))
}

fn reference(name: &Rc<str>, at: &HashMap<usize, &IdentAt>) -> Reference {
    let pos = at.get(&key(name));
    Reference {
        name: name.to_string(),
        line: pos.map(|p| p.line),
        column: pos.map(|p| p.column),
        span: pos.map(|p| (p.start, p.end)),
    }
}

/// Pushes the initializers of `bindings` (scope entries from `base` on) to be visited in source
/// order, each one that names its own binding with that binding hidden from plain references
/// (a plain `x` in `[x = x]` reads the enclosing scope, as in the evaluator and Power BI Desktop).
fn push_initializers<'a>(stack: &mut Vec<Work<'a>>, bindings: &'a [(Rc<str>, Rc<Expr>)], base: usize) {
    for (i, (_, x)) in bindings.iter().enumerate().rev() {
        if let Expr::HidesOwnName(inner) = &**x {
            stack.push(Work::Unhide);
            stack.push(Work::Expr(inner));
            stack.push(Work::Hide(base.saturating_add(i)));
        } else {
            stack.push(Work::Expr(x));
        }
    }
}

/// The expression `e`'s value is written as: `let … in Step` followed to the step's expression (a
/// bounded number of times), metadata left out.
fn result(mut e: &Expr) -> &Expr {
    for _ in 0..64 {
        match e {
            Expr::Let(bindings, body) => {
                let next = match &**body {
                    Expr::Ident(n) => bindings.iter().rev().find(|(b, _)| **b == **n).map(|(_, x)| &**x),
                    _ => None,
                };
                e = next.unwrap_or(body);
            }
            Expr::Meta(x, _) => e = x,
            _ => break,
        }
    }
    e
}

/// The value kind of `e` when its text tells it.
fn result_type(e: &Expr) -> Option<&'static str> {
    let e = result(e);
    Some(match e {
        Expr::Const(Value::Text(_)) => "Text",
        Expr::Const(Value::Number(_)) => "Number",
        Expr::Const(Value::Logical(_)) => "Logical",
        Expr::Func(..) => "Function",
        Expr::List(_) => "List",
        Expr::Record(_) => "Record",
        Expr::Call(f, _) => match &**f {
            Expr::Ident(name) => call_result(name)?,
            _ => return None,
        },
        // `Source{[Name = "…"]}[Data]`: a navigation step.
        Expr::Field(x, field, _) if &**field == "Data" && matches!(&**x, Expr::Item(..)) => "Table",
        _ => return None,
    })
}

fn call_result(name: &str) -> Option<&'static str> {
    Some(match name {
        "#table" => "Table",
        "#date" => "Date",
        "#datetime" => "DateTime",
        "#time" => "Time",
        "#duration" => "Duration",
        _ if name.starts_with("Table.") => match name.get(6..).unwrap_or_default() {
            "RowCount"
            | "ColumnCount"
            | "ApproximateRowCount"
            | "IsEmpty"
            | "IsDistinct"
            | "Contains"
            | "ContainsAll"
            | "ContainsAny"
            | "MatchesAllRows"
            | "MatchesAnyRows"
            | "HasColumns" => {
                return None;
            }
            "ColumnNames" | "Column" | "ToList" | "ToRecords" | "ToRows" | "ToColumns" | "PositionOf"
            | "PositionOfAny" | "ColumnsOfType" | "Keys" | "Split" | "SplitAt" => "List",
            "First" | "Last" | "Max" | "Min" | "SingleRow" => "Record",
            "FirstValue" => return None,
            _ => "Table",
        },
        _ if super::lib::files::external(name).is_some() => "Table",
        "Access.Database"
        | "Csv.Document"
        | "Excel.CurrentWorkbook"
        | "Excel.Workbook"
        | "Json.Document"
        | "Xml.Tables"
        | "Html.Table"
        | "Web.Page"
        | "Parquet.Document"
        | "Pdf.Tables"
        | "Folder.Files"
        | "Folder.Contents" => "Table",
        _ => return None,
    })
}
