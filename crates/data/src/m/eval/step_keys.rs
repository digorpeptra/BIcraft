//! The keys of a query's steps by their structure (G221; docs/formats/data-sources.md, *Step
//! tables kept between previews*).
//!
//! Role: hash step
//!
//! A step's key says what its value depends on: its expression, with each reference to another
//! step of the query replaced by that step's own key. So a step renamed, or moved without a
//! change to what it reads, keeps its key and those of the steps below it. The names stay in the
//! key where they may mean something else, or be seen ([`Read::by_name`], [`OBSERVERS`]): the key
//! is then made of the name and the text of the step and of every step it reads, directly or not.

use std::collections::{HashMap, HashSet};
use std::fmt::Debug;
use std::rc::Rc;

use super::reuse::{Key, KeyHasher};
use crate::m::ast::{Bindings, Expr, Handler, ListItem, Param, TypeExpr};

/// The names through which a query may see more than the values of the steps it names: the
/// document's queries, M text evaluated, and the expression or the metadata behind a value.
const OBSERVERS: &[&str] = &[
    "#shared",
    "#sections",
    "Expression.Evaluate",
    "Value.Metadata",
    "Value.Expression",
    "RowExpression.From",
    "ItemExpression.From",
];

/// Whether M text may use one of [`OBSERVERS`] (its name is in it, wherever it is).
pub(super) fn may_observe(text: &str) -> bool {
    OBSERVERS.iter().any(|o| text.contains(o))
}

/// What [`walk`] meets, in an order the expression alone sets.
enum Token<'a> {
    /// The kind of a node, or how many parts follow.
    Shape(&'static str, usize),
    /// A leaf: a literal, an operator, a type, a field's name.
    Leaf(&'a dyn Debug),
    /// A plain reference to a name.
    Name(&'a Rc<str>),
    /// `@name`.
    Inclusive(&'a Rc<str>),
    /// A name bound inside the expression: a `let` variable, a record's field, a parameter.
    Bound(&'a Rc<str>),
}

type Visit<'v> = &'v mut dyn FnMut(Token<'_>);

fn params(p: &[Param], f: Visit<'_>) {
    f(Token::Shape("params", p.len()));
    for p in p {
        f(Token::Bound(&p.name));
        f(Token::Leaf(&p.optional));
        f(Token::Leaf(&p.ty));
    }
}

fn bindings(b: &Bindings, f: Visit<'_>) {
    for (name, e) in b.iter() {
        f(Token::Bound(name));
        walk(e, f);
    }
}

/// Every part of `e`. Recursive, as evaluating is: `Limits::max_depth` bounds the nesting.
fn walk(e: &Expr, f: Visit<'_>) {
    match e {
        Expr::Const(v) => {
            f(Token::Shape("const", 1));
            f(Token::Leaf(v));
        }
        Expr::Ident(n) => f(Token::Name(n)),
        Expr::Inclusive(n) => f(Token::Inclusive(n)),
        Expr::HidesOwnName(x) => {
            f(Token::Shape("hides", 1));
            walk(x, f);
        }
        Expr::Let(b, body) => {
            f(Token::Shape("let", b.len()));
            bindings(b, f);
            walk(body, f);
        }
        Expr::If(c, t, e) => {
            f(Token::Shape("if", 3));
            walk(c, f);
            walk(t, f);
            walk(e, f);
        }
        Expr::Func(p, body) => {
            f(Token::Shape("func", 1));
            params(p, f);
            walk(body, f);
        }
        Expr::Call(x, args) => {
            f(Token::Shape("call", args.len()));
            walk(x, f);
            for a in args {
                walk(a, f);
            }
        }
        Expr::Field(x, name, optional) => {
            f(Token::Shape("field", 1));
            f(Token::Leaf(name));
            f(Token::Leaf(optional));
            walk(x, f);
        }
        Expr::Project(x, names, optional) => {
            f(Token::Shape("project", names.len()));
            f(Token::Leaf(names));
            f(Token::Leaf(optional));
            walk(x, f);
        }
        Expr::Item(x, i, optional) => {
            f(Token::Shape("item", 2));
            f(Token::Leaf(optional));
            walk(x, f);
            walk(i, f);
        }
        Expr::List(items) => {
            f(Token::Shape("list", items.len()));
            for i in items {
                match i {
                    ListItem::One(x) => {
                        f(Token::Shape("one", 1));
                        walk(x, f);
                    }
                    ListItem::Range(a, b) => {
                        f(Token::Shape("range", 2));
                        walk(a, f);
                        walk(b, f);
                    }
                }
            }
        }
        Expr::Record(b) => {
            f(Token::Shape("record", b.len()));
            bindings(b, f);
        }
        Expr::Unary(op, x) => {
            f(Token::Shape("unary", 1));
            f(Token::Leaf(op));
            walk(x, f);
        }
        Expr::Binary(op, a, b) => {
            f(Token::Shape("binary", 2));
            f(Token::Leaf(op));
            walk(a, f);
            walk(b, f);
        }
        Expr::Is(x, t) => {
            f(Token::Shape("is", 2));
            walk(x, f);
            walk_type(t, f);
        }
        Expr::As(x, t) => {
            f(Token::Shape("as", 2));
            walk(x, f);
            walk_type(t, f);
        }
        Expr::Meta(a, b) => {
            f(Token::Shape("meta", 2));
            walk(a, f);
            walk(b, f);
        }
        Expr::Type(t) => {
            f(Token::Shape("type", 1));
            walk_type(t, f);
        }
        Expr::Error(x) => {
            f(Token::Shape("error", 1));
            walk(x, f);
        }
        Expr::Try(x, handler) => {
            f(Token::Shape("try", 1));
            walk(x, f);
            match handler {
                Handler::None => f(Token::Shape("alone", 0)),
                Handler::Otherwise(h) => {
                    f(Token::Shape("otherwise", 1));
                    walk(h, f);
                }
                Handler::Catch(p, body) => {
                    f(Token::Shape("catch", 1));
                    params(p, f);
                    walk(body, f);
                }
            }
        }
        Expr::NotImplemented => f(Token::Shape("not implemented", 0)),
        Expr::StepCycle => f(Token::Shape("cycle", 0)),
    }
}

fn walk_type(t: &TypeExpr, f: Visit<'_>) {
    match t {
        TypeExpr::Prim(t) => {
            f(Token::Shape("primitive", 1));
            f(Token::Leaf(t));
        }
        TypeExpr::Nullable(t) => {
            f(Token::Shape("nullable", 1));
            walk_type(t, f);
        }
        TypeExpr::List(t) => {
            f(Token::Shape("list type", 1));
            walk_type(t, f);
        }
        TypeExpr::Record(fields, open) => {
            f(Token::Shape("record type", fields.len()));
            f(Token::Leaf(open));
            for (name, t, optional) in fields {
                f(Token::Leaf(name));
                f(Token::Leaf(optional));
                walk_type(t, f);
            }
        }
        TypeExpr::Table(t) => {
            f(Token::Shape("table type", 1));
            walk_type(t, f);
        }
        TypeExpr::Function(params, returns) => {
            f(Token::Shape("function type", 2));
            walk_type(params, f);
            walk_type(returns, f);
        }
        TypeExpr::Expr(x) => {
            f(Token::Shape("type of", 1));
            walk(x, f);
        }
    }
}

/// What one step reads.
#[derive(Default)]
struct Read {
    /// The steps it names, itself included when it does.
    steps: Vec<usize>,
    /// It names a wrapper of the query: never kept.
    outer: bool,
    /// Its key keeps the names: it names itself, names a step with `@`, or binds a name it uses
    /// that is also a step's.
    by_name: bool,
    /// It names one of [`OBSERVERS`].
    observes: bool,
}

fn read(e: &Expr, own: usize, index: &HashMap<&str, usize>, outer: &[Rc<str>]) -> Read {
    let mut used: HashSet<Rc<str>> = HashSet::new();
    let mut inclusive: HashSet<Rc<str>> = HashSet::new();
    let mut bound: HashSet<Rc<str>> = HashSet::new();
    walk(e, &mut |t| match t {
        Token::Name(n) => {
            used.insert(Rc::clone(n));
        }
        Token::Inclusive(n) => {
            used.insert(Rc::clone(n));
            inclusive.insert(Rc::clone(n));
        }
        Token::Bound(n) => {
            bound.insert(Rc::clone(n));
        }
        Token::Shape(..) | Token::Leaf(_) => {}
    });
    let mut r = Read::default();
    for n in &used {
        r.outer |= outer.contains(n);
        r.observes |= OBSERVERS.contains(&&**n);
        if let Some(&j) = index.get(&**n) {
            r.steps.push(j);
            r.by_name |= j == own || inclusive.contains(n) || bound.contains(n);
        }
    }
    r.steps.sort_unstable();
    r
}

/// A step whose key is known.
#[derive(Clone, Copy)]
struct Known {
    /// `None`: never kept.
    key: Option<Key>,
    /// It reads, directly or not, one of [`OBSERVERS`].
    observes: bool,
}

/// What the steps' values depend on besides the query's own steps.
pub(super) struct Outside<'a> {
    /// The settings and the other queries (`reuse::context`).
    pub context: &'a str,
    /// Which of the other queries `#shared` gives a value (`m::unnamed_as_null`): it changes with
    /// the names the whole query uses, so it goes in the keys of the steps that may see it.
    pub named_queries: &'a str,
    /// Another query may use one of [`OBSERVERS`] ([`may_observe`]).
    pub queries_observe: bool,
}

/// Each step's key (see the module docs); `None`: never kept (it reads a wrapper's name).
pub(super) fn step_keys(steps: &Bindings, outer: &[Rc<str>], outside: &Outside<'_>) -> Vec<Option<Key>> {
    // the first step of a name, as a reference finds it
    let index: HashMap<&str, usize> = steps
        .iter()
        .enumerate()
        .rev()
        .map(|(i, (n, _))| (&**n, i))
        .collect();
    let reads: Vec<Read> = steps
        .iter()
        .enumerate()
        .map(|(i, (_, e))| read(e, i, &index, outer))
        .collect();
    let others: Vec<Vec<usize>> = reads
        .iter()
        .enumerate()
        .map(|(i, r)| r.steps.iter().copied().filter(|j| *j != i).collect())
        .collect();
    let cyclic = crate::m::in_cycles(&others);
    // the steps in an order where each one comes after those it reads (the steps of a cycle,
    // whose keys read no other key, first)
    let mut waits: Vec<usize> = others
        .iter()
        .zip(&cyclic)
        .map(|(o, c)| if *c { 0 } else { o.len() })
        .collect();
    let mut readers: Vec<Vec<usize>> = vec![Vec::new(); steps.len()];
    for (i, o) in others.iter().enumerate() {
        for j in o {
            if let Some(r) = readers.get_mut(*j) {
                r.push(i);
            }
        }
    }
    let mut ready: Vec<usize> = (0..steps.len()).filter(|i| waits.get(*i) == Some(&0)).collect();
    let mut known: Vec<Option<Known>> = vec![None; steps.len()];
    while let Some(i) = ready.pop() {
        let (Some((_, e)), Some(r)) = (steps.get(i), reads.get(i)) else {
            continue;
        };
        let k = if r.by_name || cyclic.get(i) == Some(&true) {
            named_key(i, steps, &reads, outside)
        } else {
            let from: Vec<Known> = r
                .steps
                .iter()
                .filter_map(|j| known.get(*j).copied().flatten())
                .collect();
            if r.outer || from.iter().any(|k| k.key.is_none()) {
                Known {
                    key: None,
                    observes: false,
                }
            } else if r.observes || outside.queries_observe || from.iter().any(|k| k.observes) {
                named_key(i, steps, &reads, outside)
            } else {
                Known {
                    key: structure_key(e, &index, &known, outside.context),
                    observes: false,
                }
            }
        };
        if let Some(at) = known.get_mut(i) {
            *at = Some(k);
        }
        for w in readers.get(i).into_iter().flatten() {
            if let Some(n) = waits.get_mut(*w)
                && *n > 0
            {
                *n -= 1;
                if *n == 0 {
                    ready.push(*w);
                }
            }
        }
    }
    known.into_iter().map(|k| k.and_then(|k| k.key)).collect()
}

/// The key of a step's expression, each step it names replaced by that step's key.
fn structure_key(
    e: &Expr,
    index: &HashMap<&str, usize>,
    known: &[Option<Known>],
    context: &str,
) -> Option<Key> {
    let mut h = KeyHasher::new();
    h.part("by structure");
    h.part(context);
    let mut whole = true;
    walk(e, &mut |t| match t {
        Token::Shape(kind, n) => {
            h.part(kind);
            h.part(&n.to_string());
        }
        Token::Leaf(v) => h.part(&format!("{v:?}")),
        Token::Name(n) => match index.get(&**n) {
            Some(j) => match known.get(*j).copied().flatten().and_then(|k| k.key) {
                Some((a, b)) => {
                    h.part("step");
                    h.part(&format!("{a:x}:{b:x}"));
                }
                None => whole = false,
            },
            None => {
                h.part("name");
                h.part(n);
            }
        },
        Token::Inclusive(n) => {
            h.part("@");
            h.part(n);
        }
        Token::Bound(n) => {
            h.part("bound");
            h.part(n);
        }
    });
    whole.then(|| h.key())
}

/// The key of step `i` by the names and the text of the steps it reads, directly or not, itself
/// included.
fn named_key(i: usize, steps: &Bindings, reads: &[Read], outside: &Outside<'_>) -> Known {
    let mut seen = vec![false; steps.len()];
    let mut todo = vec![i];
    let mut observes = outside.queries_observe;
    while let Some(j) = todo.pop() {
        match seen.get_mut(j) {
            Some(s) if !*s => *s = true,
            _ => continue,
        }
        let Some(r) = reads.get(j) else { continue };
        if r.outer {
            return Known {
                key: None,
                observes: false,
            };
        }
        observes |= r.observes;
        todo.extend(r.steps.iter().copied());
    }
    let mut h = KeyHasher::new();
    h.part("by name");
    h.part(outside.context);
    if observes {
        h.part(outside.named_queries);
    }
    h.part(steps.get(i).map_or("", |(n, _)| &**n));
    for (_, (name, e)) in seen.iter().zip(steps.iter()).filter(|(s, _)| **s) {
        h.part(name);
        h.part(&format!("{e:?}"));
    }
    Known {
        key: Some(h.key()),
        observes,
    }
}
