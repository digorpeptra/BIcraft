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
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use super::blocks::{Known, Stop, known, unbound};
use super::reuse::Cancel;
use super::{BinOp, Env, Expr, Frame, Func, Interp, Slot, UnOp, Value, lib};
use crate::SourceOptions;
use crate::m::ast::{Bindings, Handler, ListItem, Param, TypeExpr};
use crate::m::cols::{Cell, Cells, Col, Flat, Rows};
use crate::m::convert::CultureInfo;
use crate::m::value::{Bin, Column, Facet, Flow, Kind, LazyFile, MError, MType, Num, Record, Table};

/// Most parts (values, expressions) of what is carried: every worker makes them again for each block.
const MOST: usize = 20_000;

/// How much deeper than the step a worker may go: its stack is a thread's usual one, where the
/// evaluator has its own.
pub(crate) const DEEPER: usize = 40;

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

/// The modules whose functions read the bytes they are given: a file listed, read by a thread of its own
/// ([`Errand`]).
const READERS: &[&str] = &[
    "Binary",
    "BinaryFormat",
    "Csv",
    "Excel",
    "Json",
    "Lines",
    "Parquet",
    "Xml",
];

fn reads_bytes(name: &str) -> bool {
    name.split_once('.')
        .is_some_and(|(module, _)| READERS.contains(&module))
}

pub(crate) fn reads_nothing_else(name: &str) -> bool {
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
    Table(Arc<PlainTable>),
    /// A file, or a part of one, not read yet.
    File(Box<LazyFile>),
}

/// A table whose cells the threads share.
#[derive(Debug)]
pub(crate) struct PlainTable {
    columns: Vec<PlainColumn>,
    rows: usize,
}

/// A column's name, type, cells and odd values.
#[derive(Debug)]
struct PlainColumn {
    name: Box<str>,
    ty: Simple,
    cells: Arc<Flat>,
    odd: Vec<Plain>,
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
    /// Files, and the functions that read them, are taken too.
    files: bool,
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

    /// Whether a thread may call the library function `name`.
    fn takes(&self, name: &str) -> bool {
        reads_nothing_else(name) || (self.files && reads_bytes(name))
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
                Func::Builtin(b) if self.takes(b.name) => Plain::Library(b),
                Func::Closure { params, body, env } => {
                    Plain::Function(Box::new(self.function(f, params, body, env)?))
                }
                _ => return None,
            },
            Value::Table(t) => Plain::Table(Arc::new(self.table(t)?)),
            Value::Lazy(l) => Plain::Table(Arc::new(self.table(l.read()?)?)),
            Value::Binary(b) if self.files && b.metadata.is_none() => {
                Plain::File(Box::new(b.unread()?.clone()))
            }
            _ => return None,
        })
    }

    /// A table of plain columns, whatever its size: only its odd values are copied.
    fn table(&mut self, t: &Table) -> Option<PlainTable> {
        if !t.keys.is_empty() || t.partition.is_some() || t.cube.is_some() {
            return None;
        }
        let cols = t.rows.cols(t.columns.len())?;
        let mut columns = Vec::with_capacity(cols.len());
        for (column, col) in t.columns.iter().zip(cols.iter()) {
            self.left = self.left.checked_sub(1)?;
            // the tables of a join, and lists, stay with the evaluator
            let cells = match &**col {
                Col::Nested(_) | Col::Lists(_) | Col::Fields(_) => return None,
                col => col.cells()?,
            };
            columns.push(PlainColumn {
                name: boxed(&column.name),
                ty: Simple::of(&column.ty)?,
                odd: self.values(cells.odd())?,
                cells: Arc::clone(cells.flat()),
            });
        }
        let rows = t.rows.len();
        Some(PlainTable { columns, rows })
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
            // a table of a database, not read yet
            Some(Known::Value(Value::Lazy(l))) if l.read().is_none() => {
                self.pending = true;
                Some(Tree::Unread)
            }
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
                let library = self.interp.builtin(name).is_some_and(|b| self.takes(b.name));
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
    /// The values of a record of the fields `names`, in this order, when each is a cell.
    pub fn fields(&self, names: &[&str]) -> Option<impl Iterator<Item = &Cell<'static>>> {
        let Plain::Record(own, values) = self else {
            return None;
        };
        let cell = |v: &'_ Plain| matches!(v, Plain::Cell(_));
        let same = own.len() == names.len() && own.iter().zip(names).all(|(a, b)| **a == **b);
        (same && values.iter().all(cell)).then(|| {
            values.iter().filter_map(|v| match v {
                Plain::Cell(c) => Some(c),
                _ => None,
            })
        })
    }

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
                file: None,
                described: e.described,
            })),
            Plain::Type(t) => Value::ty(t.make()),
            Plain::Table(t) => Value::table(t.make()),
            Plain::Library(b) => Value::Function(Rc::new(Func::Builtin(b))),
            Plain::File(f) => Value::Binary(Rc::new(Bin::file((**f).clone()))),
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

impl PlainTable {
    fn make(&self) -> Table {
        let cells = |c: &PlainColumn| {
            let odd = c.odd.iter().map(Plain::value).collect();
            Rc::new(Col::Cells(Cells::new(Arc::clone(&c.cells), odd)))
        };
        let column = |c: &PlainColumn| Column {
            name: Rc::from(&*c.name),
            ty: c.ty.make(),
        };
        Table {
            columns: self.columns.iter().map(column).collect(),
            rows: Rows::of_cols(self.rows, self.columns.iter().map(cells).collect()),
            keys: Vec::new(),
            partition: None,
            cube: None,
        }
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
    wider_text: bool,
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

impl Plain {
    /// `v` as the workers take it; `None` too when it names a binding not evaluated yet.
    pub fn of(interp: &Interp, v: &Value) -> Option<Self> {
        let mut taker = Taker {
            interp,
            files: false,
            pending: false,
            left: MOST,
            deep: 0,
            inside: Vec::new(),
        };
        taker.value(v).filter(|_| !taker.pending)
    }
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
            files: false,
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
            wider_text: interp.wider_text,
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
                wider_text: self.wider_text,
                // a worker starts no other
                by_rows: true,
                ..SourceOptions::default()
            },
            Vec::new(),
        );
        interp.culture = self.culture.clone();
        interp.deadline = self.deadline;
        interp.worker = true;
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
            files: false,
            pending: false,
            left: MOST,
            deep: 0,
            inside: Vec::new(),
        };
        match v {
            // a table made row by row here is made of its columns by the evaluator, which shares them
            Value::Table(t) if t.rows.held_cols().is_none() => Err(Stop::Slow),
            // a function, or a type, is the evaluator's own
            Value::List(_)
            | Value::Record(_)
            | Value::Number(_)
            | Value::DateTimeZone(..)
            | Value::Table(_) => taker.value(&v).map(|p| (Got::Other(p), steps)).ok_or(Stop::Slow),
            _ => Err(Stop::Slow),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Files read several at a time
// ---------------------------------------------------------------------------------------------

/// Most bytes of files being read, or read and not taken yet, beside the first of them.
const READ_AHEAD: u64 = if cfg!(test) { 2_000 } else { 192 << 20 };

/// The steps between a table that lists files and the rows of each, for threads to make a file each
/// (`pieces`).
pub(crate) struct Errand {
    /// The rows of the listing, and the bytes of the files each names.
    listed: Vec<(Option<Vec<Plain>>, u64)>,
    /// The columns of the listing, those of a type no thread takes being of any.
    columns: Vec<(Box<str>, Simple)>,
    steps: Vec<(Plain, Vec<Plain>)>,
    culture: CultureInfo,
    limits: crate::Limits,
    depth: usize,
    deadline: Option<Instant>,
    cancel: Option<Cancel>,
    stored_text: bool,
    trace: Option<crate::stamp::Trace>,
}

/// What the threads reading files share.
struct Reading {
    /// The next row to take, and the first not handed over yet.
    next: usize,
    handed: usize,
    bytes: u64,
    made: std::collections::HashMap<usize, Option<PlainTable>>,
    ended: bool,
}

/// Tells the threads to stop however the caller ends.
struct Ending<'a>(&'a Mutex<Reading>, &'a Condvar);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        locked(self.0).ended = true;
        self.1.notify_all();
    }
}

fn locked(m: &Mutex<Reading>) -> std::sync::MutexGuard<'_, Reading> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn waiting<'a>(c: &Condvar, g: std::sync::MutexGuard<'a, Reading>) -> std::sync::MutexGuard<'a, Reading> {
    c.wait(g).unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Errand {
    /// The calls `steps`, each a function and its arguments after the table, on the rows of `t` from `from` on;
    /// `None` when a thread may not make one.
    pub fn of<'v>(
        interp: &Interp,
        t: &Table,
        from: usize,
        steps: impl Iterator<Item = (&'v Value, &'v [Value])>,
    ) -> Option<Self> {
        if bicraft_scan::configured_threads() < 2 {
            return None;
        }
        let mut taker = Taker {
            interp,
            files: true,
            pending: false,
            left: MOST,
            deep: 0,
            inside: Vec::new(),
        };
        let mut calls = Vec::new();
        for (f, args) in steps {
            calls.push((taker.value(f)?, taker.values(args)?));
        }
        if taker.pending {
            return None;
        }
        let any = Simple::of(&MType::any())?;
        // the rows as threads take them, and the bytes of the files they name
        let rows = from..t.rows.len();
        let listed = rows.map(|row| {
            let values = t.rows.row(row);
            let size = |v: &Value| match v {
                Value::Binary(b) => b.unread_size().ok().flatten().unwrap_or(0),
                _ => 0,
            };
            let bytes = values.iter().map(size).fold(1, u64::saturating_add);
            taker.left = MOST;
            (taker.values(&values), bytes)
        });
        let listed = listed.collect();
        Some(Self {
            listed,
            columns: t
                .columns
                .iter()
                .map(|c| (boxed(&c.name), Simple::of(&c.ty).unwrap_or(any)))
                .collect(),
            steps: calls,
            culture: interp.culture.clone(),
            limits: crate::Limits {
                max_eval_depth: interp
                    .limits
                    .max_eval_depth
                    .min(interp.depth.saturating_add(READER_DEPTH)),
                ..interp.limits
            },
            depth: interp.depth,
            deadline: interp.deadline,
            cancel: interp.cancel.clone(),
            stored_text: interp.stored_text,
            trace: interp.trace.clone(),
        })
    }

    fn own(&self) -> Reader {
        let mut interp = Interp::new(
            &SourceOptions {
                limits: crate::Limits {
                    max_millis: 0,
                    ..self.limits
                },
                cancel: self.cancel.clone(),
                stored_text: self.stored_text,
                trace: self.trace.clone(),
                ..SourceOptions::default()
            },
            Vec::new(),
        );
        interp.culture = self.culture.clone();
        interp.deadline = self.deadline;
        interp.depth = self.depth;
        let steps = self
            .steps
            .iter()
            .map(|(f, args)| (f.value(), args.iter().map(Plain::value).collect()));
        let columns = self.columns.iter().map(|(name, ty)| Column {
            name: Rc::from(&**name),
            ty: ty.make(),
        });
        Reader {
            interp,
            steps: steps.collect(),
            columns: columns.collect(),
        }
    }

    /// Reads the files listed, several at a time, and hands the table of each to `take` in their order, with its
    /// place; one no thread could read comes without a table. The first error `take` returns ends it.
    pub fn run<E>(&self, mut take: impl FnMut(usize, Option<Rc<Table>>) -> Result<(), E>) -> Result<(), E> {
        let listed = &self.listed;
        let shared = Mutex::new(Reading {
            next: 0,
            handed: 0,
            bytes: 0,
            made: std::collections::HashMap::new(),
            ended: false,
        });
        let turn = Condvar::new();
        let ends = bicraft_env::deadline::here();
        let work = || {
            let _ends = bicraft_env::deadline::enter(ends.clone());
            let mut own = None;
            loop {
                let mut now = locked(&shared);
                let (at, row, bytes) = loop {
                    let Some((row, bytes)) = listed.get(now.next).filter(|_| !now.ended) else {
                        return;
                    };
                    let room = now.bytes == 0 || now.bytes.saturating_add(*bytes) <= READ_AHEAD;
                    if room && now.next < now.handed.saturating_add(AHEAD) {
                        break (now.next, row, *bytes);
                    }
                    now = waiting(&turn, now);
                };
                now.next = at.saturating_add(1);
                now.bytes = now.bytes.saturating_add(bytes);
                drop(now);
                let read = || {
                    let own = own.get_or_insert_with(|| self.own());
                    own.read(row.as_ref()?)
                };
                let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read));
                locked(&shared).made.insert(at, made.unwrap_or(None));
                turn.notify_all();
            }
        };
        std::thread::scope(|scope| {
            let _ending = Ending(&shared, &turn);
            let threads = bicraft_scan::configured_threads().min(listed.len());
            let mut started = 0usize;
            for _ in 0..threads {
                let thread = std::thread::Builder::new()
                    .name("bicraft-m-file".into())
                    .stack_size(READER_STACK)
                    .spawn_scoped(scope, work);
                started = started.saturating_add(usize::from(thread.is_ok()));
            }
            for (at, (_, bytes)) in listed.iter().enumerate() {
                let made = if started == 0 {
                    None
                } else {
                    let mut now = locked(&shared);
                    loop {
                        if let Some(made) = now.made.remove(&at) {
                            break made;
                        }
                        now = waiting(&turn, now);
                    }
                };
                take(at, made.map(|m| Rc::new(m.make())))?;
                let mut now = locked(&shared);
                now.handed = at.saturating_add(1);
                now.bytes = now.bytes.saturating_sub(*bytes);
                drop(now);
                turn.notify_all();
            }
            Ok(())
        })
    }
}

/// What a thread that reads files calls: its own evaluator, the steps and the columns of the listing.
struct Reader {
    interp: Interp,
    steps: Vec<(Value, Vec<Value>)>,
    columns: Vec<Column>,
}

impl Reader {
    /// The rows of the file listed by `row`; `None`: the evaluator reads it, or says why it cannot.
    fn read(&mut self, row: &[Plain]) -> Option<PlainTable> {
        let mut v = Value::table(Table {
            columns: self.columns.clone(),
            rows: vec![row.iter().map(Plain::value).collect::<Vec<_>>()].into(),
            keys: Vec::new(),
            partition: None,
            cube: None,
        });
        for (f, args) in &self.steps {
            let args = std::iter::once(v).chain(args.iter().cloned()).collect();
            v = self.interp.call(f, args).ok()?;
        }
        let Value::Table(t) = v else { return None };
        if self.interp.describes {
            return None;
        }
        let mut taker = Taker {
            interp: &self.interp,
            files: false,
            pending: false,
            left: MOST,
            deep: 0,
            inside: Vec::new(),
        };
        taker.table(&t)
    }
}

/// Files read ahead of the one handed over.
const AHEAD: usize = 8;
/// The stack of a thread that reads files, and how much deeper than the step its functions may go: an eighth of the
/// evaluator's.
const READER_STACK: usize = 32 << 20;
const READER_DEPTH: usize = 200;
