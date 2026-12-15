//! Column lineage through a query's applied steps (G123, `model.lineage`): where a column of a
//! query's result comes from, walking the steps back from the result.
//!
//! Role: find column step m-expression
//!
//! The steps are read, never evaluated. Each step's M is parsed and, when it is one of the table
//! functions this module knows, the column is followed through it: a rename gives its old name,
//! an expanded merge gives the column of the merged query, an added column gives the columns its
//! formula reads, a navigation (`Source{[Item="Sales"]}[Data]`) goes to the step it navigates.
//! A step that reads no other step (a source call, an entered table) is the column's source; a
//! name that is not a step is another query. Anything else (a custom function, an append, a
//! join, a step written as an `if`) ends the walk with the reason, so the trace never claims more
//! than the text shows.

use std::collections::HashSet;
use std::ops::Range;

use super::ast::{Expr, Handler, ListItem};
use super::parser::parse;
use super::steps::{self, Steps};
use super::value::Value;
use crate::Limits;

/// Most field reads listed for a computed column.
const MAX_READS: usize = 64;
/// Deepest nesting the walkers descend into.
const MAX_DEPTH: usize = 128;
/// Longest expression text kept in an origin, in characters.
const MAX_EXPRESSION: usize = 400;

/// One step that touches the column, from the source towards the result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hop {
    pub step: String,
    /// The function the step calls (`Table.RenameColumns`), when it calls one.
    pub function: Option<String>,
    /// `renamed`, `type`, `transformed`, `replaced`, `duplicated`, `expanded`, `merged`,
    /// `navigated`, `promoted_headers`, `touched` (the step names the column).
    pub action: &'static str,
    /// The column's name before the step.
    pub from: String,
    /// Its name after the step.
    pub to: String,
    /// More about the step: the navigation's keys, the merged column's field.
    pub detail: Option<String>,
}

/// Where the walk ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// The step reads no other step: a source call (a file, a database), an entered table.
    Source {
        step: String,
        column: String,
        /// The step's byte range in the query (to find the source calls it holds).
        span: Range<usize>,
    },
    /// Another query: a reference, or the query a merge joined.
    Query {
        step: String,
        query: String,
        column: String,
    },
    /// Computed by the step from columns of `before` (the step it reads).
    Computed {
        step: String,
        function: Option<String>,
        expression: String,
        reads: Vec<String>,
        before: Option<String>,
    },
    /// The walk cannot tell.
    Unknown { step: Option<String>, reason: String },
}

/// A column's way through a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trace {
    /// The hops, from the source towards the result.
    pub hops: Vec<Hop>,
    pub origin: Origin,
}

/// One step of the walk: its name, M and span.
struct Item {
    name: String,
    expression: String,
    function: Option<String>,
    span: Range<usize>,
}

/// What one step does to the column.
enum Next {
    /// Go on in step (or query) `prev`, the column then named `name`.
    Go {
        prev: String,
        name: String,
        pending: Option<String>,
    },
    Done(Origin),
}

/// The way of column `column` through query `src`, from step `from_step` (default: the result)
/// back to where it starts.
pub fn trace(src: &str, column: &str, from_step: Option<&str>, limits: &Limits) -> Trace {
    let st = match steps::steps(src, limits) {
        Ok(st) => st,
        Err(e) => {
            return Trace {
                hops: Vec::new(),
                origin: Origin::Unknown {
                    step: None,
                    reason: format!("the query does not parse: {e}"),
                },
            };
        }
    };
    let items = items(&st);
    let start = match from_step {
        Some(n) => st.find(n),
        None => st
            .result_step
            .or_else(|| (st.is_let && !items.is_empty()).then(|| items.len().saturating_sub(1))),
    };
    let Some(mut cur) = start else {
        return Trace {
            hops: Vec::new(),
            origin: Origin::Unknown {
                step: from_step.map(str::to_string),
                reason: "the query has no such step".into(),
            },
        };
    };
    let mut hops = Vec::new();
    let mut name = column.to_string();
    let mut pending: Option<String> = None;
    let mut seen: HashSet<usize> = HashSet::new();
    let origin = loop {
        if !seen.insert(cur) {
            break Origin::Unknown {
                step: items.get(cur).map(|i| i.name.clone()),
                reason: "the steps read each other in a cycle".into(),
            };
        }
        let Some(item) = items.get(cur) else {
            break Origin::Unknown {
                step: None,
                reason: "internal: step index out of range".into(),
            };
        };
        let e = match parse(&item.expression, limits) {
            Ok(e) => e,
            Err(err) => {
                break Origin::Unknown {
                    step: Some(item.name.clone()),
                    reason: format!("the step does not parse: {err}"),
                };
            }
        };
        let mut w = Walk {
            item,
            hops: Vec::new(),
        };
        let next = w.expr(&e, name.clone(), pending.take(), 0);
        // the hops of one step were found from its outer call inwards
        hops.extend(w.hops);
        match next {
            Next::Done(o) => break o,
            Next::Go {
                prev,
                name: n,
                pending: p,
            } => {
                name = n;
                pending = p;
                match st.find(&prev).filter(|i| *i < items.len()) {
                    Some(i) => cur = i,
                    None => {
                        break match pending.take() {
                            // an expand of a column no step made: a record or table column of the
                            // source
                            Some(field) => Origin::Unknown {
                                step: Some(item.name.clone()),
                                reason: format!(
                                    "field `{field}` is expanded from column `{name}` of `{prev}`, \
                                     which no step of the query makes"
                                ),
                            },
                            None => Origin::Query {
                                step: item.name.clone(),
                                query: prev,
                                column: name,
                            },
                        };
                    }
                }
            }
        }
    };
    hops.reverse();
    Trace { hops, origin }
}

/// The steps, and the result as one more step when it is an expression rather than a step name.
fn items(st: &Steps) -> Vec<Item> {
    let mut out: Vec<Item> = st
        .steps
        .iter()
        .map(|s| Item {
            name: s.name.clone(),
            expression: s.expression.clone(),
            function: s.function.clone(),
            span: s.expr_span.clone(),
        })
        .collect();
    if st.is_let && st.result_step.is_none() {
        out.push(Item {
            name: "(result)".into(),
            expression: st.result.clone(),
            function: None,
            span: st.result_span.clone(),
        });
    }
    out
}

struct Walk<'a> {
    item: &'a Item,
    hops: Vec<Hop>,
}

fn ident(e: &Expr) -> Option<&str> {
    match e {
        Expr::Ident(n) => Some(n),
        _ => None,
    }
}

fn text(e: &Expr) -> Option<String> {
    match e {
        Expr::Const(Value::Text(t)) => Some(t.to_string()),
        _ => None,
    }
}

/// The items of a list literal.
fn list(e: &Expr) -> Option<Vec<&Expr>> {
    match e {
        Expr::List(items) => items
            .iter()
            .map(|i| match i {
                ListItem::One(x) => Some(x),
                ListItem::Range(..) => None,
            })
            .collect(),
        _ => None,
    }
}

fn texts(e: &Expr) -> Option<Vec<String>> {
    list(e)?.into_iter().map(text).collect()
}

/// `{{"a", …}, {"b", …}}` or `{"a", …}`: the first text of each pair.
fn pairs(e: &Expr) -> Vec<Vec<&Expr>> {
    let Some(items) = list(e) else {
        return Vec::new();
    };
    if items.iter().all(|i| matches!(i, Expr::List(_))) {
        items.into_iter().filter_map(list).collect()
    } else {
        vec![items]
    }
}

/// A table function whose first argument is not a table: it makes one.
fn makes_a_table(f: &str) -> bool {
    matches!(
        f,
        "Table.FromRows"
            | "Table.FromRecords"
            | "Table.FromList"
            | "Table.FromColumns"
            | "Table.FromValue"
            | "Table.FromPartitions"
            | "#table"
    )
}

/// The `[name]` fields `e` reads from a row (`each [A]`, `(r) => r[A]`), in order, without
/// duplicates.
fn field_reads(e: &Expr) -> Vec<String> {
    let mut out = Vec::new();
    let rows: Vec<String> = match e {
        Expr::Func(params, _) => params.iter().map(|p| p.name.to_string()).collect(),
        _ => vec!["_".into()],
    };
    reads_at(e, &rows, &mut out, 0);
    out
}

fn reads_at(e: &Expr, rows: &[String], out: &mut Vec<String>, depth: usize) {
    if depth > MAX_DEPTH || out.len() >= MAX_READS {
        return;
    }
    let d = depth.saturating_add(1);
    let mut go = |x: &Expr| reads_at(x, rows, out, d);
    match e {
        Expr::Field(base, name, _) => {
            if ident(base).is_some_and(|b| rows.iter().any(|r| r == b)) {
                let n = name.to_string();
                if !out.contains(&n) {
                    out.push(n);
                }
            } else {
                go(base);
            }
        }
        Expr::Project(base, ..) | Expr::Unary(_, base) | Expr::Error(base) | Expr::HidesOwnName(base) => {
            go(base)
        }
        Expr::Let(b, body) => {
            for (_, x) in b.iter() {
                go(x);
            }
            go(body);
        }
        Expr::Record(b) => {
            for (_, x) in b.iter() {
                go(x);
            }
        }
        Expr::If(a, b, c) => {
            go(a);
            go(b);
            go(c);
        }
        Expr::Func(_, body) => go(body),
        Expr::Call(f, args) => {
            go(f);
            for a in args {
                go(a);
            }
        }
        Expr::Item(a, b, _) | Expr::Binary(_, a, b) | Expr::Meta(a, b) => {
            go(a);
            go(b);
        }
        Expr::List(items) => {
            for i in items {
                match i {
                    ListItem::One(x) => go(x),
                    ListItem::Range(a, b) => {
                        go(a);
                        go(b);
                    }
                }
            }
        }
        Expr::Is(x, _) | Expr::As(x, _) => go(x),
        Expr::Try(x, h) => {
            go(x);
            match h {
                Handler::None => {}
                Handler::Otherwise(o) => go(o),
                Handler::Catch(_, c) => go(c),
            }
        }
        Expr::Const(_)
        | Expr::Ident(_)
        | Expr::Inclusive(_)
        | Expr::Type(_)
        | Expr::NotImplemented
        | Expr::StepCycle => {}
    }
}

/// The keys of a navigation record (`[Schema="dbo", Item="Sales"]`), or of a `{0}` index.
fn nav_detail(key: &Expr) -> String {
    match key {
        Expr::Record(b) => b
            .iter()
            .map(|(k, v)| match text(v) {
                Some(t) => format!("{k}={t}"),
                None => format!("{k}=…"),
            })
            .collect::<Vec<_>>()
            .join(", "),
        Expr::Const(Value::Number(n)) => format!("{{{}}}", n.f()),
        _ => "…".into(),
    }
}

fn clip(s: &str) -> String {
    if s.chars().count() > MAX_EXPRESSION {
        let mut t: String = s.chars().take(MAX_EXPRESSION).collect();
        t.push('…');
        t
    } else {
        s.to_string()
    }
}

impl Walk<'_> {
    fn step(&self) -> String {
        self.item.name.clone()
    }

    fn unknown(&self, reason: impl Into<String>) -> Next {
        Next::Done(Origin::Unknown {
            step: Some(self.step()),
            reason: reason.into(),
        })
    }

    fn source(&self, column: String) -> Next {
        Next::Done(Origin::Source {
            step: self.step(),
            column,
            span: self.item.span.clone(),
        })
    }

    fn computed(&self, f: &str, reads: Vec<String>, before: Option<&Expr>) -> Next {
        Next::Done(Origin::Computed {
            step: self.step(),
            function: Some(f.to_string()),
            expression: clip(self.item.expression.trim()),
            reads,
            before: before.and_then(ident).map(str::to_string),
        })
    }

    fn hop(&mut self, f: &str, action: &'static str, from: &str, to: &str, detail: Option<String>) {
        self.hops.push(Hop {
            step: self.step(),
            function: Some(f.to_string()),
            action,
            from: from.to_string(),
            to: to.to_string(),
            detail,
        });
    }

    /// Follows column `name` through expression `e` of the step.
    fn expr(&mut self, e: &Expr, name: String, pending: Option<String>, depth: usize) -> Next {
        if depth > MAX_DEPTH {
            return self.unknown("the step nests too deeply");
        }
        match e {
            Expr::Ident(p) => Next::Go {
                prev: p.to_string(),
                name,
                pending,
            },
            Expr::Field(..) | Expr::Item(..) => {
                // navigation: `Source{[Item="Sales"]}[Data]` goes to `Source`
                let mut root: &Expr = e;
                let mut keys = Vec::new();
                let mut n = 0usize;
                while n < MAX_DEPTH {
                    n = n.saturating_add(1);
                    match root {
                        Expr::Field(b, field, _) => {
                            keys.push(format!("[{field}]"));
                            root = b;
                        }
                        Expr::Item(b, key, _) => {
                            keys.push(nav_detail(key));
                            root = b;
                        }
                        _ => break,
                    }
                }
                keys.reverse();
                let detail = keys.join(" ");
                match root {
                    Expr::Ident(p) => {
                        self.hops.push(Hop {
                            step: self.step(),
                            function: None,
                            action: "navigated",
                            from: name.clone(),
                            to: name.clone(),
                            detail: Some(detail),
                        });
                        Next::Go {
                            prev: p.to_string(),
                            name,
                            pending,
                        }
                    }
                    Expr::Call(..) => {
                        // navigation into a source call made in this step
                        self.hops.push(Hop {
                            step: self.step(),
                            function: self.item.function.clone(),
                            action: "navigated",
                            from: name.clone(),
                            to: name.clone(),
                            detail: Some(detail),
                        });
                        self.source(name)
                    }
                    _ => self.unknown("the step navigates into a value BIcraft does not follow"),
                }
            }
            Expr::Call(f, args) => {
                let Some(f) = ident(f) else {
                    return self.unknown("the step calls a computed function");
                };
                self.call(f, args, name, pending, depth)
            }
            Expr::Const(_) => self.source(name),
            _ => self.unknown("the step's M is not a table function BIcraft follows"),
        }
    }

    fn call(&mut self, f: &str, args: &[Expr], name: String, pending: Option<String>, depth: usize) -> Next {
        if makes_a_table(f) {
            return self.source(name);
        }
        if !f.starts_with("Table.") {
            // a library function (`Csv.Document`, `Sql.Database`): a source; a function of the
            // model (no dot) is not followed
            return if f.contains('.') {
                self.source(name)
            } else {
                self.unknown(format!(
                    "the step calls function `{f}`, which BIcraft does not follow"
                ))
            };
        }
        let Some(first) = args.first() else {
            return self.unknown(format!("`{f}` without arguments"));
        };
        let arg = |i: usize| args.get(i);
        let mut name = name;
        let mut pending = pending;
        match f {
            "Table.Combine" => {
                let parts: Vec<String> = list(first)
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(ident)
                    .map(str::to_string)
                    .collect();
                return self.unknown(format!(
                    "the step appends several tables ({}): the column comes from each",
                    parts.join(", ")
                ));
            }
            "Table.Join" | "Table.FuzzyJoin" => {
                return self.unknown("the step joins two tables: the column may come from either");
            }
            "Table.RenameColumns" => {
                if let Some(old) = arg(1).map(pairs).unwrap_or_default().iter().find_map(|p| {
                    let (old, new) = (text(p.first()?)?, text(p.get(1)?)?);
                    (new == name).then_some(old)
                }) {
                    self.hop(f, "renamed", &old, &name, None);
                    name = old;
                }
            }
            "Table.TransformColumnTypes" => {
                if arg(1)
                    .map(pairs)
                    .unwrap_or_default()
                    .iter()
                    .any(|p| p.first().and_then(|x| text(x)).as_deref() == Some(name.as_str()))
                {
                    self.hop(f, "type", &name, &name, None);
                }
            }
            "Table.TransformColumns" => {
                if arg(1)
                    .map(pairs)
                    .unwrap_or_default()
                    .iter()
                    .any(|p| p.first().and_then(|x| text(x)).as_deref() == Some(name.as_str()))
                {
                    self.hop(f, "transformed", &name, &name, None);
                }
            }
            "Table.ReplaceValue" => {
                if arg(4).and_then(texts).is_some_and(|c| c.contains(&name))
                    || arg(4).and_then(text).as_deref() == Some(name.as_str())
                {
                    self.hop(f, "replaced", &name, &name, None);
                }
            }
            "Table.DuplicateColumn" => {
                if let (Some(src), Some(new)) = (arg(1).and_then(text), arg(2).and_then(text))
                    && new == name
                {
                    self.hop(f, "duplicated", &src, &name, None);
                    name = src;
                }
            }
            "Table.AddColumn" => {
                if arg(1).and_then(text).as_deref() == Some(name.as_str()) {
                    let reads = arg(2).map(field_reads).unwrap_or_default();
                    return self.computed(f, reads, Some(first));
                }
            }
            "Table.AddIndexColumn" => {
                if arg(1).and_then(text).as_deref() == Some(name.as_str()) {
                    return self.computed(f, Vec::new(), Some(first));
                }
            }
            "Table.CombineColumns" => {
                if arg(3).and_then(text).as_deref() == Some(name.as_str()) {
                    let reads = arg(1).and_then(texts).unwrap_or_default();
                    return self.computed(f, reads, Some(first));
                }
            }
            "Table.SplitColumn" => {
                if let Some(src) = arg(1).and_then(text) {
                    let made = match arg(3).and_then(texts) {
                        Some(names) => names.contains(&name),
                        None => name
                            .strip_prefix(src.as_str())
                            .is_some_and(|r| r.starts_with('.')),
                    };
                    if made {
                        return self.computed(f, vec![src], Some(first));
                    }
                }
            }
            "Table.Unpivot" | "Table.UnpivotOtherColumns" => {
                let made = [arg(2), arg(3)]
                    .into_iter()
                    .flatten()
                    .any(|x| text(x).as_deref() == Some(name.as_str()));
                if made {
                    let reads = if f == "Table.Unpivot" {
                        arg(1).and_then(texts).unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    return self.computed(f, reads, Some(first));
                }
            }
            "Table.Pivot" => {
                if arg(1).and_then(texts).is_some_and(|v| v.contains(&name)) {
                    let reads = arg(3).and_then(text).into_iter().collect();
                    return self.computed(f, reads, Some(first));
                }
            }
            "Table.Group" => {
                let keys = arg(1)
                    .and_then(|k| texts(k).or_else(|| text(k).map(|t| vec![t])))
                    .unwrap_or_default();
                if !keys.contains(&name) {
                    let agg = arg(2)
                        .map(pairs)
                        .unwrap_or_default()
                        .into_iter()
                        .find(|p| p.first().and_then(|x| text(x)).as_deref() == Some(name.as_str()));
                    return match agg {
                        Some(p) => {
                            let reads = p.get(1).map(|x| field_reads(x)).unwrap_or_default();
                            self.computed(f, reads, Some(first))
                        }
                        None => self.unknown(format!("the grouping has no column `{name}`")),
                    };
                }
            }
            "Table.ExpandTableColumn" | "Table.ExpandRecordColumn" => {
                if let (Some(col), Some(fields)) = (arg(1).and_then(text), arg(2).and_then(texts)) {
                    let names = arg(3).and_then(texts).unwrap_or_else(|| fields.clone());
                    if let Some(k) = names.iter().position(|n| *n == name)
                        && let Some(field) = fields.get(k)
                    {
                        self.hop(
                            f,
                            "expanded",
                            &col,
                            &name,
                            Some(format!("field `{field}` of column `{col}`")),
                        );
                        pending = Some(field.clone());
                        name = col;
                    }
                }
            }
            "Table.NestedJoin" | "Table.AddJoinColumn" => {
                // NestedJoin(t, keys, other, other_keys, new, …); AddJoinColumn(t, keys, other, other_keys, new)
                if arg(4).and_then(text).as_deref() == Some(name.as_str()) {
                    let Some(field) = pending.take() else {
                        return self.computed(f, Vec::new(), Some(first));
                    };
                    return match arg(2).and_then(ident) {
                        Some(other) => {
                            self.hop(f, "merged", &field, &name, Some(format!("from `{other}`")));
                            Next::Go {
                                prev: other.to_string(),
                                name: field,
                                pending: None,
                            }
                        }
                        None => self.unknown("the merge joins a computed table"),
                    };
                }
            }
            "Table.PromoteHeaders" => {
                self.hop(
                    f,
                    "promoted_headers",
                    &name,
                    &name,
                    Some("the name comes from the first row".into()),
                );
            }
            _ => {
                let quoted = format!("\"{}\"", name.replace('"', "\"\""));
                if self.item.expression.contains(&quoted) {
                    self.hop(f, "touched", &name, &name, None);
                }
            }
        }
        self.expr(first, name, pending, depth.saturating_add(1))
    }
}
