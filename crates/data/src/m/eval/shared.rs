//! `#shared`, `#sections` and `Expression.Evaluate` (G108; docs/formats/data-sources.md, *The
//! shared environment*).
//!
//! Role: evaluate m-expression
//!
//! `#shared` is a record of the document's queries (the evaluation's shared queries, in their
//! order), then the library's names in ordinal order: the functions the evaluator runs, the
//! constants and types of BIcraft's catalogue, and the documented functions it does not run.
//! `#sections` is `[Section1 = [<query> = …, …]]`. Building either evaluates no query: a query
//! field holds a [`Value::QueryRef`], read the first time a step uses it, through the query's own
//! slot (so once per evaluation, inside the privacy firewall's partitions, and a query that
//! reads itself is a cyclic reference). A documented function the evaluator lacks is a
//! [`Func::Library`]: a function value whose call says why it does not run, as a reference to
//! its name in a query does.
//!
//! `Expression.Evaluate(text, environment)` evaluates `text` with only the environment record's
//! fields in scope (and the `#` intrinsics): no enclosing step, query or library name.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::OnceLock;

use super::{Frame, Interp, Slot};
use crate::m::value::{Func, Record, Res, Value, Values, expr_err, fatal};

/// The library names `#shared` lists, in ordinal order, without the `#` intrinsics (which
/// Desktop's `#shared` does not list either).
fn library_names() -> &'static [&'static str] {
    static NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut set: BTreeSet<&'static str> = BTreeSet::new();
        set.extend(crate::m::lib::table().keys().copied());
        set.extend(bicraft_mlang::functions().iter().map(|f| f.name));
        set.extend(bicraft_mlang::constants().iter().map(|c| c.name));
        set.extend(crate::m::catalog::documented_names());
        set.into_iter().filter(|n| !n.starts_with('#')).collect()
    })
}

/// The message of `Expression.Evaluate`'s error for `text`, which does not parse (`e`): the
/// range of the token where parsing stopped, `[line,column-line,column]` (end exclusive, empty at
/// the end of the text), then what was wrong. A missing operand (the text ends or a keyword
/// comes where an expression is due) is Power BI Desktop's "Token Literal expected."; other
/// errors keep BIcraft's own words.
fn syntax_message(text: &str, e: crate::Error, limits: &crate::Limits) -> String {
    let crate::Error::Syntax {
        line,
        column,
        message,
        ..
    } = e
    else {
        return e.to_string();
    };
    let width = crate::m::lexer::tokenize(text, limits)
        .ok()
        .and_then(|toks| {
            toks.into_iter()
                .find(|t| t.line == line && t.column == column)
                .and_then(|t| text.get(t.start..t.end).map(|w| w.chars().count()))
        })
        .unwrap_or(0);
    let what = if message == "unexpected end of input" || message.starts_with("unexpected keyword") {
        "Token Literal expected.".to_string()
    } else {
        message
    };
    format!("[{line},{column}-{line},{}] {what}", column.saturating_add(width))
}

/// A name Expression.Evaluate's environment does not bind.
pub(super) fn not_in_environment<T>(name: &str) -> Res<T> {
    expr_err(format!(
        "The name '{name}' is not in the environment given to Expression.Evaluate."
    ))
}

impl Interp {
    /// The shared queries' names, each once (the first of equal names, as a reference finds it),
    /// with their slot.
    fn query_fields(&self) -> Vec<(Rc<str>, Value)> {
        let mut seen = HashSet::new();
        self.globals
            .iter()
            .flat_map(|g| g.names.iter().enumerate())
            .filter(|(_, n)| seen.insert(Rc::clone(n)))
            .map(|(i, n)| (Rc::clone(n), Value::QueryRef(i)))
            .collect()
    }

    /// `#shared`: the document's queries, unread, then the library (built once per evaluation).
    pub(super) fn shared_record(&mut self) -> Res<Value> {
        if let Some(v) = &self.shared_record {
            return Ok(v.clone());
        }
        let mut fields = self.query_fields();
        let library = library_names();
        self.tick(fields.len().saturating_add(library.len()) as u64)?;
        let taken: HashSet<Rc<str>> = fields.iter().map(|(n, _)| Rc::clone(n)).collect();
        for &name in library {
            if taken.contains(name) {
                continue;
            }
            let v = if let Some(c) = crate::m::lib::constant(name, self) {
                c
            } else if let Some(b) = self.builtin(name) {
                Value::Function(Rc::new(Func::Builtin(b)))
            } else {
                Value::Function(Rc::new(Func::Library(Rc::from(name))))
            };
            fields.push((Rc::from(name), v));
        }
        let v = Value::Record(Rc::new(Record::new(fields)));
        self.shared_record = Some(v.clone());
        Ok(v)
    }

    /// `#sections`: `[Section1 = [<query> = …]]`, the queries unread (built once per evaluation).
    pub(super) fn sections_record(&mut self) -> Res<Value> {
        if let Some(v) = &self.sections_record {
            return Ok(v.clone());
        }
        let fields = self.query_fields();
        self.tick(fields.len() as u64)?;
        let section = Value::Record(Rc::new(Record::new(fields)));
        let v = Value::record(vec![("Section1", section)]);
        self.sections_record = Some(v.clone());
        Ok(v)
    }

    /// [`Interp::resolve`], and a connector's deferred record read: `v` where it is used as a
    /// value (an operator's operand, a library function's argument), never where it is only
    /// passed on or its type tested.
    pub(crate) fn read(&mut self, v: Value) -> Res<Value> {
        match v {
            Value::Deferred(d) => d.force(self),
            v @ Value::QueryRef(_) => self.resolve(v).map(Value::bare),
            v => Ok(v),
        }
    }

    /// `v`, a query read through `#shared` or `#sections` evaluated (in its slot, as a reference
    /// by name); any other value as it is.
    pub(crate) fn resolve(&mut self, v: Value) -> Res<Value> {
        let Value::QueryRef(i) = v else {
            return Ok(v);
        };
        match self.globals.clone() {
            Some(g) => self.force(&g, i),
            None => expr_err("A query of the shared environment is not part of this evaluation."),
        }
    }

    /// `Expression.Evaluate(text, environment)`: `text` evaluated with only `environment`'s
    /// fields in scope (`None`: none).
    pub(crate) fn evaluate_text(&mut self, text: &str, environment: Option<&Record>) -> Res<Value> {
        let (expr, idents) = match crate::m::parser::parse_with_idents(text, &self.limits) {
            Ok(x) => x,
            Err(e @ crate::Error::LimitExceeded(_)) => return fatal(e),
            Err(e) => return expr_err(syntax_message(text, e, &self.limits)),
        };
        let (names, values) = match environment {
            Some(r) => (r.names.to_vec(), r.values.clone()),
            None => (Vec::new(), Values::default()),
        };
        // the text's names are all checked before it runs: the first one the environment does
        // not give is the error, even in a branch never taken (Power BI Desktop 2.160.1233.0)
        let unbound = crate::m::check::free_references(&expr, &idents)
            .into_iter()
            .find(|r| !r.name.starts_with('#') && r.line.is_some() && !names.iter().any(|n| **n == *r.name));
        if let Some(r) = unbound {
            let (line, column) = (r.line.unwrap_or(1), r.column.unwrap_or(1));
            let written = r
                .span
                .and_then(|(s, e)| text.get(s..e))
                .map_or(0, |w| w.chars().count());
            return expr_err(format!(
                "[{line},{column}-{line},{}] The name '{}' does not exist in the current context.",
                column.saturating_add(written),
                r.name
            ));
        }
        let frame = Rc::new(Frame {
            names,
            slots: values
                .iter()
                .map(|v| RefCell::new(Slot::Done(v.clone(), 0)))
                .collect(),
            parent: None,
            sealed: true,
            hides: None,
        });
        self.eval_whole(&expr, &Some(frame))
    }
}
