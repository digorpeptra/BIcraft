//! Functions the row functions' compiled form has no node for, carried to the scan pool's workers and
//! run there by an evaluator of their own (G248; docs/formats/data-sources.md, *Steps by blocks*).
//!
//! Role: evaluate m-expression (fast-path)
//!
//! [`Carried::of`] copies a function (its expression, the values of the names it reads, the functions
//! of the query it calls) into a form a thread may take; each worker makes the function again and
//! calls it, so values, errors and steps are the evaluator's own. Only functions that read nothing
//! but their arguments, the culture and the limits are carried: a worker has no clock, no
//! connector, no file and no query. What a worker cannot decide (an error, a limit, a value no
//! thread may hand back) is left to the evaluator, in row order.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use super::blocks::{Known, Stop, known, unbound};
use super::reuse::Cancel;
use super::{BinOp, Env, Expr, Frame, Func, Interp, Slot, UnOp, Value, lib};
use crate::SourceOptions;
use crate::m::ast::{Bindings, Handler, ListItem, Param, TypeExpr};
use crate::m::cols::Cell;
use crate::m::convert::CultureInfo;
use crate::m::value::{Facet, Flow, Kind, MError, MType, Num, Record};

/// Most parts (values, expressions) of what is carried: every worker makes them again for each block.
const MOST: usize = 20_000;

/// How much deeper than the step a worker may go: its stack is a thread's usual one, where the
/// evaluator has its own.
const DEEPER: usize = 40;

/// The library modules whose functions read only their arguments, the culture and the limits.
/// Those that read the clock, or draw numbers from it, stop the worker, which has none: the row is the
/// evaluator's.
const MODULES: &[&str] = &[
    "Byte",
    "Character",
    "Combiner",
    "Comparer",
    "Currency",
    "Date",
    "DateTime",
    "DateTimeZone",
    "Decimal",
    "Double",
    "Duration",
    "Int16",
    "Int32",
    "Int64",
    "Int8",
    "List",
    "Logical",
    "Number",
    "Percentage",
    "Record",
    "Replacer",
    "Single",
    "Splitter",
    "Table",
    "Text",
    "Time",
];

fn reads_nothing_else(name: &str) -> bool {
    match name.split_once('.') {
        Some((module, _)) => MODULES.binary_search(&module).is_ok(),
        None => matches!(
            name,
            "#date" | "#datetime" | "#datetimezone" | "#duration" | "#table" | "#time"
        ),
    }
}

/// A value any thread may take.
#[derive(Debug, Clone)]
pub(crate) enum Plain {
    Cell(Cell<'static>),
    Number(Num),
    Zoned(i64, i32),
    List(Vec<Plain>),
    Record(Vec<Box<str>>, Vec<Plain>),
    Error(Box<PlainError>),
    Type(Simple),
    Library(&'static lib::Builtin),
    Function(Box<Function>),
}

#[derive(Debug, Clone)]
pub(crate) struct PlainError {
    reason: String,
    message: String,
    detail: Plain,
    parameters: Plain,
    code: Plain,
    view: bool,
    described: bool,
}

/// A type without fields.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Simple {
    kind: Kind,
    nullable: bool,
    facet: Facet,
}

impl Simple {
    pub fn of(t: &MType) -> Option<Self> {
        (t.fields.is_none() && t.ext.is_none()).then_some(Self {
            kind: t.kind,
            nullable: t.nullable,
            facet: t.facet,
        })
    }

    pub fn make(self) -> MType {
        MType {
            nullable: self.nullable,
            ..MType::facet(self.kind, self.facet)
        }
    }
}

/// A function of the query: its parameters, its body, and the names it reads outside.
#[derive(Debug, Clone)]
pub(crate) struct Function {
    params: Vec<Parameter>,
    body: Tree,
    names: Vec<(Box<str>, Plain)>,
}

#[derive(Debug, Clone)]
struct Parameter {
    name: Box<str>,
    optional: bool,
    ty: Option<Simple>,
}

type Named = Vec<(Box<str>, Tree)>;

/// An [`Expr`] any thread may take.
#[derive(Debug, Clone)]
enum Tree {
    Const(Plain),
    Name(Box<str>, bool),
    Own(Box<Tree>),
    Let(Named, Box<Tree>),
    Record(Named),
    If(Box<[Tree; 3]>),
    Function(Vec<Parameter>, Box<Tree>),
    Call(Box<Tree>, Vec<Tree>),
    Field(Box<Tree>, Box<str>, bool),
    Project(Box<Tree>, Vec<Box<str>>, bool),
    Item(Box<[Tree; 2]>, bool),
    /// Each item, and the last one of a range.
    List(Vec<(Tree, Option<Tree>)>),
    Unary(UnOp, Box<Tree>),
    Binary(BinOp, Box<[Tree; 2]>),
    /// `is` (`false`) or `as` (`true`).
    Typed(Box<Tree>, Type, bool),
    Type(Type),
    Error(Box<Tree>),
    Try(Box<Tree>),
    Otherwise(Box<[Tree; 2]>),
    Catch(Box<Tree>, Vec<Parameter>, Box<Tree>),
    /// A name not evaluated yet: what reads it is the evaluator's.
    Unread,
}

#[derive(Debug, Clone)]
enum Type {
    Simple(Simple),
    Nullable(Box<Type>),
    Of(Box<Tree>),
}

// ---------------------------------------------------------------------------------------------
// Taking a function away
// ---------------------------------------------------------------------------------------------

struct Taker<'a> {
    interp: &'a Interp,
    pending: bool,
    /// How many parts may still be taken.
    left: usize,
    /// How deep the part being taken is: making it again goes as deep.
    deep: usize,
    /// The functions being taken: one that reads itself is not carried.
    inside: Vec<*const Func>,
}

/// What the names of a function's body are bound to.
struct Scope<'a> {
    env: &'a Env,
    /// The names it binds itself, the innermost last; a hidden one is empty.
    own: Vec<Rc<str>>,
    /// The others it reads.
    names: Vec<(Box<str>, Plain)>,
}

fn boxed(s: &str) -> Box<str> {
    Box::from(s)
}

impl Taker<'_> {
    /// One more part, inside the one being taken, made by `take`.
    fn part<T>(&mut self, take: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        self.left = self.left.checked_sub(1)?;
        self.deep += 1;
        let made = if self.deep > DEEPER { None } else { take(self) };
        self.deep -= 1;
        made
    }

    fn value(&mut self, v: &Value) -> Option<Plain> {
        self.part(|me| me.value_part(v))
    }

    fn value_part(&mut self, v: &Value) -> Option<Plain> {
        if let Some(c) = Cell::of(v) {
            return Some(Plain::Cell(c.into_owned()));
        }
        Some(match v {
            Value::Number(n) => Plain::Number(*n),
            Value::DateTimeZone(ms, offset) => Plain::Zoned(*ms, *offset),
            Value::List(l) => Plain::List(self.values(l)?),
            Value::Record(r) if !r.view_error && r.ty.is_none() => Plain::Record(
                r.names.iter().map(|n| boxed(n)).collect(),
                self.values(&r.values)?,
            ),
            Value::Error(e) => Plain::Error(Box::new(PlainError {
                reason: e.reason.clone(),
                message: e.message.clone(),
                detail: self.value(&e.detail)?,
                parameters: self.value(&e.parameters)?,
                code: self.value(&e.code)?,
                view: e.view,
                described: e.described,
            })),
            Value::Type(t) => Plain::Type(Simple::of(t)?),
            Value::Function(f) => match &**f {
                Func::Builtin(b) if reads_nothing_else(b.name) => Plain::Library(b),
                Func::Closure { params, body, env } => {
                    Plain::Function(Box::new(self.function(f, params, body, env)?))
                }
                _ => return None,
            },
            _ => return None,
        })
    }

    fn values(&mut self, vs: &[Value]) -> Option<Vec<Plain>> {
        if vs.len() > self.left {
            return None;
        }
        vs.iter().map(|v| self.value(v)).collect()
    }

    fn function(&mut self, f: &Rc<Func>, params: &[Param], body: &Expr, env: &Env) -> Option<Function> {
        let me = Rc::as_ptr(f);
        if self.inside.contains(&me) {
            return None;
        }
        self.inside.push(me);
        let mut scope = Scope {
            env,
            own: params.iter().map(|p| Rc::clone(&p.name)).collect(),
            names: Vec::new(),
        };
        let body = self.tree(body, &mut scope)?;
        self.inside.pop();
        Some(Function {
            params: parameters(params)?,
            body,
            names: scope.names,
        })
    }

    fn name(&mut self, name: &str, scope: &mut Scope<'_>) -> Option<Tree> {
        let here = || Some(Tree::Name(boxed(name), false));
        if scope.own.iter().any(|n| **n == *name) || scope.names.iter().any(|(n, _)| **n == *name) {
            return here();
        }
        match known(self.interp, scope.env, name) {
            Some(Known::Value(v)) => {
                let v = self.value(&v)?;
                scope.names.push((boxed(name), v));
                here()
            }
            Some(Known::Pending) => {
                self.pending = true;
                Some(Tree::Unread)
            }
            Some(Known::Other) => None,
            // the worker finds a name of the library itself
            None => {
                let library = self
                    .interp
                    .builtin(name)
                    .is_some_and(|b| reads_nothing_else(b.name));
                (unbound(self.interp, scope.env, name)
                    && (library || lib::constant(name, self.interp).is_some()))
                .then(here)
                .flatten()
            }
        }
    }

    fn named(&mut self, bindings: &Bindings, scope: &mut Scope<'_>) -> Option<Named> {
        let from = scope.own.len();
        scope.own.extend(bindings.iter().map(|(n, _)| Rc::clone(n)));
        let mut out = Vec::with_capacity(bindings.len());
        for (i, (name, e)) in bindings.iter().enumerate() {
            let tree = match &**e {
                // its own name is the one outside
                Expr::HidesOwnName(e) => {
                    let place = from.saturating_add(i);
                    *scope.own.get_mut(place)? = Rc::from("");
                    let tree = self.tree(e, scope)?;
                    *scope.own.get_mut(place)? = Rc::clone(name);
                    Tree::Own(Box::new(tree))
                }
                e => self.tree(e, scope)?,
            };
            out.push((boxed(name), tree));
        }
        Some(out)
    }

    fn trees(&mut self, es: &[Expr], scope: &mut Scope<'_>) -> Option<Vec<Tree>> {
        es.iter().map(|e| self.tree(e, scope)).collect()
    }

    fn pair(&mut self, a: &Expr, b: &Expr, scope: &mut Scope<'_>) -> Option<Box<[Tree; 2]>> {
        Some(Box::new([self.tree(a, scope)?, self.tree(b, scope)?]))
    }

    /// A function's body, its parameters bound.
    fn inner(&mut self, params: &[Param], body: &Expr, scope: &mut Scope<'_>) -> Option<Tree> {
        let outer = scope.own.len();
        scope.own.extend(params.iter().map(|p| Rc::clone(&p.name)));
        let body = self.tree(body, scope);
        scope.own.truncate(outer);
        body
    }

    fn ty(&mut self, t: &TypeExpr, scope: &mut Scope<'_>) -> Option<Type> {
        Some(match t {
            TypeExpr::Prim(t) => Type::Simple(Simple::of(t)?),
            TypeExpr::Nullable(t) => Type::Nullable(Box::new(self.ty(t, scope)?)),
            TypeExpr::Expr(e) => Type::Of(Box::new(self.tree(e, scope)?)),
            _ => return None,
        })
    }

    fn tree(&mut self, e: &Expr, scope: &mut Scope<'_>) -> Option<Tree> {
        self.part(|me| me.tree_part(e, scope))
    }

    fn tree_part(&mut self, e: &Expr, scope: &mut Scope<'_>) -> Option<Tree> {
        let one = |me: &mut Self, e: &Expr, scope: &mut Scope<'_>| me.tree(e, scope).map(Box::new);
        Some(match e {
            Expr::Const(v) => Tree::Const(self.value(v)?),
            Expr::Ident(name) => self.name(name, scope)?,
            Expr::Inclusive(name) if scope.own.iter().any(|n| **n == **name) => Tree::Name(boxed(name), true),
            Expr::Let(bindings, body) => {
                let outer = scope.own.len();
                let bindings = self.named(bindings, scope)?;
                let body = one(self, body, scope)?;
                scope.own.truncate(outer);
                Tree::Let(bindings, body)
            }
            Expr::Record(fields) => {
                let outer = scope.own.len();
                let fields = self.named(fields, scope)?;
                scope.own.truncate(outer);
                Tree::Record(fields)
            }
            Expr::If(c, t, f) => Tree::If(Box::new([
                self.tree(c, scope)?,
                self.tree(t, scope)?,
                self.tree(f, scope)?,
            ])),
            Expr::Func(params, body) => {
                let body = self.inner(params, body, scope)?;
                Tree::Function(parameters(params)?, Box::new(body))
            }
            Expr::Call(f, args) => Tree::Call(one(self, f, scope)?, self.trees(args, scope)?),
            Expr::Field(x, name, opt) => Tree::Field(one(self, x, scope)?, boxed(name), *opt),
            Expr::Project(x, names, opt) => Tree::Project(
                one(self, x, scope)?,
                names.iter().map(|n| boxed(n)).collect(),
                *opt,
            ),
            Expr::Item(x, i, opt) => Tree::Item(self.pair(x, i, scope)?, *opt),
            Expr::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for i in items {
                    out.push(match i {
                        ListItem::One(x) => (self.tree(x, scope)?, None),
                        ListItem::Range(a, b) => (self.tree(a, scope)?, Some(self.tree(b, scope)?)),
                    });
                }
                Tree::List(out)
            }
            Expr::Unary(op, x) => Tree::Unary(*op, one(self, x, scope)?),
            Expr::Binary(op, a, b) => Tree::Binary(*op, self.pair(a, b, scope)?),
            Expr::Is(x, t) => Tree::Typed(one(self, x, scope)?, self.ty(t, scope)?, false),
            Expr::As(x, t) => Tree::Typed(one(self, x, scope)?, self.ty(t, scope)?, true),
            Expr::Type(t) => Tree::Type(self.ty(t, scope)?),
            Expr::Error(x) => Tree::Error(one(self, x, scope)?),
            Expr::Try(x, Handler::None) => Tree::Try(one(self, x, scope)?),
            Expr::Try(x, Handler::Otherwise(o)) => Tree::Otherwise(self.pair(x, o, scope)?),
            Expr::Try(x, Handler::Catch(params, body)) => {
                let x = one(self, x, scope)?;
                let body = self.inner(params, body, scope)?;
                Tree::Catch(x, parameters(params)?, Box::new(body))
            }
            Expr::Inclusive(_)
            | Expr::HidesOwnName(_)
            | Expr::Meta(..)
            | Expr::NotImplemented
            | Expr::StepCycle => return None,
        })
    }
}

fn parameters(params: &[Param]) -> Option<Vec<Parameter>> {
    let one = |p: &Param| {
        Some(Parameter {
            name: boxed(&p.name),
            optional: p.optional,
            ty: match &p.ty {
                Some(t) => Some(Simple::of(t)?),
                None => None,
            },
        })
    };
    params.iter().map(one).collect()
}

// ---------------------------------------------------------------------------------------------
// Making it again
// ---------------------------------------------------------------------------------------------

impl Plain {
    pub fn value(&self) -> Value {
        let values = |vs: &[Plain]| vs.iter().map(Plain::value).collect::<Vec<_>>();
        match self {
            Plain::Cell(c) => c.value(),
            Plain::Number(n) => Value::Number(*n),
            Plain::Zoned(ms, offset) => Value::DateTimeZone(*ms, *offset),
            Plain::List(vs) => Value::list(values(vs)),
            Plain::Record(names, vs) => record(shared_names(names), values(vs)),
            Plain::Error(e) => Value::Error(Rc::new(MError {
                reason: e.reason.clone(),
                message: e.message.clone(),
                detail: e.detail.value(),
                parameters: e.parameters.value(),
                code: e.code.value(),
                view: e.view,
                described: e.described,
            })),
            Plain::Type(t) => Value::ty(t.make()),
            Plain::Library(b) => Value::Function(Rc::new(Func::Builtin(b))),
            Plain::Function(f) => {
                let (names, slots) = f
                    .names
                    .iter()
                    .map(|(n, v)| (Rc::from(&**n), RefCell::new(Slot::Done(v.value(), 0))))
                    .unzip();
                Value::Function(Rc::new(Func::Closure {
                    params: Rc::new(f.params.iter().map(Parameter::make).collect()),
                    body: Rc::new(f.body.make()),
                    env: Some(Rc::new(Frame {
                        names,
                        slots,
                        parent: None,
                        sealed: false,
                        hides: None,
                    })),
                }))
            }
        }
    }

    /// [`Self::value`], a record's names shared with the one made before when they are the same.
    pub fn value_after(&self, last: &mut Option<Rc<Vec<Rc<str>>>>) -> Value {
        let Plain::Record(names, values) = self else {
            return self.value();
        };
        let same =
            |l: &&Rc<Vec<Rc<str>>>| l.len() == names.len() && l.iter().zip(names).all(|(a, b)| **a == **b);
        let shared = match last.as_ref().filter(same) {
            Some(l) => Rc::clone(l),
            None => Rc::clone(last.insert(shared_names(names))),
        };
        record(shared, values.iter().map(Plain::value).collect())
    }
}

fn shared_names(names: &[Box<str>]) -> Rc<Vec<Rc<str>>> {
    Rc::new(names.iter().map(|n| Rc::from(&**n)).collect())
}

fn record(names: Rc<Vec<Rc<str>>>, values: Vec<Value>) -> Value {
    Value::Record(Rc::new(Record {
        names,
        values: values.into(),
        view_error: false,
        ty: None,
    }))
}

impl Parameter {
    fn make(&self) -> Param {
        Param {
            name: Rc::from(&*self.name),
            optional: self.optional,
            ty: self.ty.map(Simple::make),
        }
    }
}

impl Type {
    fn make(&self) -> TypeExpr {
        match self {
            Type::Simple(t) => TypeExpr::Prim(t.make()),
            Type::Nullable(t) => TypeExpr::Nullable(Box::new(t.make())),
            Type::Of(e) => TypeExpr::Expr(Box::new(e.make())),
        }
    }
}

fn bindings(named: &Named) -> Bindings {
    Rc::new(
        named
            .iter()
            .map(|(n, e)| (Rc::from(&**n), Rc::new(e.make())))
            .collect(),
    )
}

impl Tree {
    fn make(&self) -> Expr {
        let one = |t: &Tree| Box::new(t.make());
        let params = |ps: &[Parameter]| Rc::new(ps.iter().map(Parameter::make).collect::<Vec<_>>());
        match self {
            Tree::Const(v) => Expr::Const(v.value()),
            Tree::Name(n, false) => Expr::Ident(Rc::from(&**n)),
            Tree::Name(n, true) => Expr::Inclusive(Rc::from(&**n)),
            Tree::Own(x) => Expr::HidesOwnName(one(x)),
            Tree::Let(named, body) => Expr::Let(bindings(named), one(body)),
            Tree::Record(named) => Expr::Record(bindings(named)),
            Tree::If(parts) => {
                let [c, t, f] = &**parts;
                Expr::If(one(c), one(t), one(f))
            }
            Tree::Function(ps, body) => Expr::Func(params(ps), Rc::new(body.make())),
            Tree::Call(f, args) => Expr::Call(one(f), args.iter().map(Tree::make).collect()),
            Tree::Field(x, name, opt) => Expr::Field(one(x), Rc::from(&**name), *opt),
            Tree::Project(x, names, opt) => {
                Expr::Project(one(x), names.iter().map(|n| Rc::from(&**n)).collect(), *opt)
            }
            Tree::Item(parts, opt) => {
                let [x, i] = &**parts;
                Expr::Item(one(x), one(i), *opt)
            }
            Tree::List(items) => Expr::List(
                items
                    .iter()
                    .map(|(a, b)| match b {
                        None => ListItem::One(a.make()),
                        Some(b) => ListItem::Range(a.make(), b.make()),
                    })
                    .collect(),
            ),
            Tree::Unary(op, x) => Expr::Unary(*op, one(x)),
            Tree::Binary(op, parts) => {
                let [a, b] = &**parts;
                Expr::Binary(*op, one(a), one(b))
            }
            Tree::Typed(x, t, false) => Expr::Is(one(x), Box::new(t.make())),
            Tree::Typed(x, t, true) => Expr::As(one(x), Box::new(t.make())),
            Tree::Type(t) => Expr::Type(Box::new(t.make())),
            Tree::Error(x) => Expr::Error(one(x)),
            Tree::Try(x) => Expr::Try(one(x), Handler::None),
            Tree::Otherwise(parts) => {
                let [x, o] = &**parts;
                Expr::Try(one(x), Handler::Otherwise(one(o)))
            }
            Tree::Catch(x, ps, body) => Expr::Try(one(x), Handler::Catch(params(ps), Rc::new(body.make()))),
            // stops the evaluation where it is read, which no `try` catches
            Tree::Unread => Expr::StepCycle,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Running it
// ---------------------------------------------------------------------------------------------

/// A function the workers call.
pub(crate) struct Carried {
    function: Plain,
    /// It names a binding not evaluated yet: taken again, it may leave fewer rows.
    pub pending: bool,
    culture: CultureInfo,
    limits: crate::Limits,
    depth: usize,
    deadline: Option<Instant>,
    cancel: Option<Cancel>,
    stored_text: bool,
}

/// A worker's own evaluator, the function made for it.
pub(crate) struct Own {
    interp: Interp,
    function: Value,
    depth: usize,
}

/// What a worker makes of a call.
pub(crate) enum Got {
    Cell(Cell<'static>),
    /// A value no cell holds.
    Other(Plain),
}

impl Carried {
    /// `f` as the workers take it; `None` when it may read something else than its arguments, or is a
    /// value they do not take.
    pub fn of(interp: &Interp, f: &Value) -> Option<Self> {
        // with these, the evaluator counts or asks for more than the values
        if interp.by_rows || !interp.prefix_ok() || !matches!(f, Value::Function(_)) {
            return None;
        }
        let mut taker = Taker {
            interp,
            pending: false,
            left: MOST,
            deep: 0,
            inside: Vec::new(),
        };
        let function = taker.value(f)?;
        let mut limits = interp.limits;
        // past what is left, the evaluator says so
        limits.max_steps = limits.max_steps.saturating_sub(interp.steps);
        limits.max_eval_depth = limits.max_eval_depth.min(interp.depth.saturating_add(DEEPER));
        Some(Self {
            function,
            pending: taker.pending,
            culture: interp.culture.clone(),
            limits,
            depth: interp.depth,
            deadline: interp.deadline,
            cancel: interp.cancel.clone(),
            stored_text: interp.stored_text,
        })
    }

    /// The function made for this thread.
    pub fn own(&self) -> Own {
        let mut interp = Interp::new(
            &SourceOptions {
                limits: crate::Limits {
                    max_millis: 0,
                    ..self.limits
                },
                cancel: self.cancel.clone(),
                stored_text: self.stored_text,
                // a worker starts no other
                by_rows: true,
                ..SourceOptions::default()
            },
            Vec::new(),
        );
        interp.culture = self.culture.clone();
        interp.deadline = self.deadline;
        Own {
            interp,
            function: self.function.value(),
            depth: self.depth,
        }
    }
}

impl Own {
    /// The function called with `args`, and the steps counted; [`Stop::Slow`]: only the evaluator can.
    pub fn call(&mut self, args: Vec<Value>) -> Result<(Got, u64), Stop> {
        // a call stopped by a limit leaves them where it was
        self.interp.depth = self.depth;
        let before = self.interp.steps;
        let v = self.interp.call(&self.function, args);
        let steps = self.interp.steps.saturating_sub(before);
        let v = match v {
            Ok(v) => v,
            Err(Flow::Err(_) | Flow::Fatal(_)) => return Err(Stop::Slow),
        };
        if let Some(c) = Cell::of(&v) {
            return Ok((Got::Cell(c.into_owned()), steps));
        }
        let mut taker = Taker {
            interp: &self.interp,
            pending: false,
            left: MOST,
            deep: 0,
            inside: Vec::new(),
        };
        match v {
            // a function, or a type, is the evaluator's own
            Value::List(_) | Value::Record(_) | Value::Number(_) | Value::DateTimeZone(..) => {
                taker.value(&v).map(|p| (Got::Other(p), steps)).ok_or(Stop::Slow)
            }
            _ => Err(Stop::Slow),
        }
    }
}
