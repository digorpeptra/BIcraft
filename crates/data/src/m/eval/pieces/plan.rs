//! The tree of steps of a query evaluated in pieces: which steps it has, and which columns of its files are read
//! (G1074).
//!
//! Role: parse m-expression (streaming)
//!
//! The bindings of the query are followed from its result down to its files without being evaluated; only the
//! arguments of the steps are, once. What a step names among its arguments, or two steps read, is evaluated whole,
//! as the evaluator does it, and is a leaf of the tree.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::super::stream::{Base as CsvFile, builtin};
use super::super::{Env, Frame, Interp, blocks, conforms, lib};
use super::{Carry, Join, Joining, Node, PIECE_ROWS, Shared, Step};
use crate::m::ast::{Expr, ListItem, Param};
use crate::m::check::free_references;
use crate::m::lib::delta_prune::Condition;
use crate::m::remote;
use crate::m::value::{Flow, Func, Value};

/// Deepest tree of steps read.
const MAX_DEPTH: usize = 200;
/// The steps whose rows out are, for each row in, those it gives alone, of the same columns whatever the rows.
const ROW_WISE: &[&str] = &[
    "Table.AddColumn",
    "Table.Buffer",
    "Table.CombineColumns",
    "Table.CombineColumnsToRecord",
    "Table.DuplicateColumn",
    "Table.ExpandListColumn",
    "Table.ExpandRecordColumn",
    "Table.ExpandTableColumn",
    "Table.PrefixColumns",
    "Table.RemoveColumns",
    "Table.RemoveRowsWithErrors",
    "Table.RenameColumns",
    "Table.ReorderColumns",
    "Table.ReplaceErrorValues",
    "Table.ReplaceValue",
    "Table.SelectColumns",
    "Table.SelectRows",
    "Table.SelectRowsWithErrors",
    "Table.SplitColumn",
    "Table.StopFolding",
    "Table.TransformColumnNames",
    "Table.TransformColumnTypes",
    "Table.TransformColumns",
    "Table.Unpivot",
    "Table.UnpivotOtherColumns",
];

/// The steps called on all the rows, once every piece is there.
const WHOLE: &[&str] = &[
    "Table.AddRankColumn",
    "Table.FillUp",
    "Table.LastN",
    "Table.Pivot",
    "Table.RemoveLastN",
    "Table.ReverseRows",
    "Table.Sort",
];

/// The functions whose result is another each time they are called: the steps are not called as often here.
const DRAWN: &[&str] = &[
    "List.Random",
    "Number.Random",
    "Number.RandomBetween",
    "Text.NewGuid",
];

/// The bindings of a `let`.
type Steps = Vec<(Rc<str>, Rc<Expr>)>;

/// The query read into a tree.
#[derive(Default)]
pub(super) struct Planner {
    /// The bindings read whole, and those whose expression is in the tree.
    whole: HashSet<*const Expr>,
    inside: HashSet<*const Expr>,
    /// Those that two steps of the tree read, and what they share of each.
    twice: HashSet<*const Expr>,
    shared: HashMap<*const Expr, Rc<RefCell<Shared>>>,
    /// The bindings the arguments name, by the steps they do.
    named: HashSet<*const Expr>,
    /// The scopes of the `let`s read, by their bindings: made once, however often the tree is.
    frames: HashMap<*const Steps, Rc<Frame>>,
    pub(super) slots: Vec<(Rc<Frame>, usize)>,
    /// The names of the columns of the steps the arguments ask them of; `None`: the step is evaluated whole.
    heads: HashMap<*const Expr, Option<Value>>,
    /// The Delta tables opened, by their folders, with the arguments.
    deltas: HashMap<*const Expr, (Vec<Value>, Rc<lib::delta::Opened>)>,
    stages: usize,
    /// The bytes of the files read in pieces, and whether files are read one after the other.
    bytes: u64,
    files: bool,
    /// Whether a step asks for all the rows of its table (`Table.Buffer`).
    pub(super) buffered: bool,
    /// Whether the query may read what is said of a value beside it (`Value.Metadata`): the rows in pieces drop it.
    pub(super) asks_metadata: bool,
    /// Whether the query is one of a connector: its source takes the steps it can.
    connected: bool,
    /// The step the privacy firewall follows what is read for.
    step: Option<usize>,
    depth: usize,
}

/// Why the tree is not made.
enum Unplanned {
    /// A binding is both in the tree and read whole: the tree is made again without it.
    Again,
    Other,
}

impl From<Flow> for Unplanned {
    fn from(_: Flow) -> Self {
        Unplanned::Other
    }
}

type Planned<T> = Result<T, Unplanned>;

fn is_table_function(f: &Value) -> bool {
    matches!(f, Value::Function(f) if matches!(&**f, Func::Builtin(_)))
}

impl Planner {
    fn stage(&mut self) -> usize {
        self.stages += 1;
        self.stages
    }

    fn step(&mut self, f: Value, name: &'static str, args: Vec<Value>, carry: Carry) -> Step {
        let stage = self.stage();
        Step {
            stage,
            f,
            name,
            args,
            carry,
        }
    }

    fn base(&mut self, e: &Expr, env: &Env) -> Node {
        Node::Base {
            stage: self.stage(),
            e: e.clone(),
            env: env.clone(),
            of: self.step,
            made: None,
        }
    }

    /// Notes the bindings `e` names, and those their expressions do: they are evaluated whole, none of them in
    /// the tree.
    fn names(&mut self, interp: &Interp, e: &Expr, env: &Env) -> Planned<()> {
        self.names_of(interp, e, env, false)
    }

    /// [`Self::names`]; `beside`: evaluated while the rows of the tree are read, so never a connector's.
    fn names_of(&mut self, interp: &Interp, e: &Expr, env: &Env, beside: bool) -> Planned<()> {
        let mut todo: Vec<(Rc<Expr>, Env)> = vec![(Rc::new(e.clone()), env.clone())];
        while let Some((e, env)) = todo.pop() {
            for r in free_references(&e, &[]) {
                if beside && function_of(interp, &env, &r.name) {
                    // (a source is not asked two things at once)
                    return Err(Unplanned::Other);
                }
                if let Some((frame, i)) = interp.pending(&env, &r.name)
                    && let Some(x) = Interp::pending_expr(&frame, i)
                    && self.named.insert(Rc::as_ptr(&x))
                {
                    if self.inside.contains(&Rc::as_ptr(&x)) {
                        self.whole.insert(Rc::as_ptr(&x));
                        return Err(Unplanned::Again);
                    }
                    let (inner, env) = Interp::initializer(&frame, i, &x);
                    todo.push((Rc::new(inner.clone()), env));
                }
            }
        }
        Ok(())
    }

    /// `e` with the names of a step's columns in the place of `Table.ColumnNames(step)`: a few of its rows give them,
    /// so that the step is not evaluated whole for them. `None`: there is none, or not where it is looked for.
    fn with_heads(&mut self, interp: &mut Interp, e: &Expr, env: &Env) -> Planned<Option<Expr>> {
        if self.connected || self.depth >= MAX_DEPTH {
            return Ok(None);
        }
        self.depth += 1;
        let made = self.with_heads_inner(interp, e, env);
        self.depth -= 1;
        made
    }

    fn with_heads_inner(&mut self, interp: &mut Interp, e: &Expr, env: &Env) -> Planned<Option<Expr>> {
        if let Expr::Call(f, args) = e
            && let (Expr::Ident(name), [Expr::Ident(step)]) = (&**f, args.as_slice())
            && **name == *"Table.ColumnNames"
            && blocks::unbound(interp, env, name)
        {
            return self.head_names(interp, step, env);
        }
        if let Expr::Call(f, args) = e
            && let (Expr::Ident(name), [Expr::Call(called, given)]) = (&**f, args.as_slice())
            && **name == *"Table.ColumnNames"
            && blocks::unbound(interp, env, name)
            && let Some(names) = large_names(interp, called, given, env)
        {
            return Ok(Some(Expr::Const(names)));
        }
        let mut one = |e: &Expr| self.with_heads(interp, e, env);
        Ok(match e {
            Expr::Call(f, args) => {
                let made = args.iter().map(&mut one).collect::<Planned<Vec<_>>>()?;
                made.iter().any(Option::is_some).then(|| {
                    let args = made.into_iter().zip(args);
                    Expr::Call(
                        f.clone(),
                        args.map(|(m, a)| m.unwrap_or_else(|| a.clone())).collect(),
                    )
                })
            }
            Expr::List(items) => {
                let mut any = false;
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(match item {
                        ListItem::One(x) => match one(x)? {
                            Some(x) => {
                                any = true;
                                ListItem::One(x)
                            }
                            None => item.clone(),
                        },
                        ListItem::Range(..) => item.clone(),
                    });
                }
                any.then_some(Expr::List(out))
            }
            Expr::Binary(op, a, b) => match (one(a)?, one(b)?) {
                (None, None) => None,
                (x, y) => {
                    let or = |made: Option<Expr>, was: &Expr| Box::new(made.unwrap_or_else(|| was.clone()));
                    Some(Expr::Binary(*op, or(x, a), or(y, b)))
                }
            },
            Expr::Item(list, at, opt) => one(list)?.map(|list| Expr::Item(Box::new(list), at.clone(), *opt)),
            // (its parameters could hide the step's name: the body of `each` has none of a step)
            Expr::Func(params, body) if params.iter().all(|p| *p.name == *"_") => {
                one(body)?.map(|body| Expr::Func(Rc::clone(params), Rc::new(body)))
            }
            _ => None,
        })
    }

    /// The names of the columns of the step `step`, as a list.
    fn head_names(&mut self, interp: &mut Interp, step: &Rc<str>, env: &Env) -> Planned<Option<Expr>> {
        let Some((frame, i)) = interp.pending(env, step) else {
            return Ok(None);
        };
        let Some(x) = Interp::pending_expr(&frame, i) else {
            return Ok(None);
        };
        let at = Rc::as_ptr(&x);
        if let Some(names) = self.heads.get(&at) {
            return Ok(names.clone().map(Expr::Const));
        }
        // (one that raises does it as the step it is)
        let names = match interp.eval_first_rows(&Expr::Ident(Rc::clone(step)), env, 1) {
            Ok((Value::Table(t), _)) => {
                let names = t.columns.iter().map(|c| Value::Text(Rc::clone(&c.name)));
                Some(Value::list(names.collect()))
            }
            Ok(_) | Err(Flow::Err(_)) => None,
            Err(Flow::Fatal(_)) => return Err(Unplanned::Other),
        };
        self.heads.insert(at, names.clone());
        Ok(names.map(Expr::Const))
    }

    fn values(&mut self, interp: &mut Interp, args: &[&Expr], env: &Env) -> Planned<Vec<Value>> {
        let mut out = Vec::with_capacity(args.len());
        for a in args {
            let read = self.with_heads(interp, a, env)?;
            let a = read.as_ref().unwrap_or(a);
            self.names_of(interp, a, env, self.connected)?;
            out.push(interp.eval(a, env)?);
        }
        Ok(out)
    }

    fn walk(&mut self, interp: &mut Interp, e: &Expr, env: &Env) -> Planned<Node> {
        if self.depth >= MAX_DEPTH {
            return Err(Unplanned::Other);
        }
        self.depth += 1;
        let node = self.walk_inner(interp, e, env);
        self.depth -= 1;
        node
    }

    /// `f`, done for the step that binding `i` of `frame` is.
    fn for_binding<T>(
        &mut self,
        interp: &mut Interp,
        frame: &Rc<Frame>,
        i: usize,
        f: impl FnOnce(&mut Self, &mut Interp) -> T,
    ) -> T {
        let (before, name) = (self.step, frame.names.get(i));
        let shared = interp.globals.as_ref().is_some_and(|g| Rc::ptr_eq(g, frame));
        if let (Some(fw), Some(name)) = (interp.firewall.as_mut(), name) {
            let n = fw.enter_apart(shared.then_some(name), name, before);
            self.step = Some(n);
        }
        let out = f(self, interp);
        if let (Some(fw), Some(_), Some(n)) = (interp.firewall.as_mut(), name, self.step) {
            fw.pause(n);
        }
        self.step = before;
        out
    }

    fn walk_inner(&mut self, interp: &mut Interp, e: &Expr, env: &Env) -> Planned<Node> {
        if self.connected && navigates(interp, e, env) {
            let v = interp.eval(e, env)?;
            return match remote::is_table(&v) {
                true => Ok(Node::Remote {
                    stage: self.stage(),
                    v,
                    of: self.step,
                }),
                false => Err(Unplanned::Other),
            };
        }
        match e {
            Expr::Ident(name) => {
                let Some((frame, i)) = interp.pending(env, name) else {
                    return Ok(self.base(e, env));
                };
                let Some(x) = Interp::pending_expr(&frame, i) else {
                    return Ok(self.base(e, env));
                };
                let at = Rc::as_ptr(&x);
                if self.whole.contains(&at) || self.named.contains(&at) {
                    self.names(interp, e, env)?;
                    return Ok(self.base(e, env));
                }
                if let Some(shared) = self.shared.get(&at) {
                    return Ok(Node::Shared(Rc::clone(shared)));
                }
                if !self.inside.insert(at) {
                    // (of a connector's table each reader may ask for what it needs: the evaluator tells)
                    match self.connected {
                        true => self.whole.insert(at),
                        false => self.twice.insert(at),
                    };
                    return Err(Unplanned::Again);
                }
                self.slots.push((Rc::clone(&frame), i));
                let (inner, env) = Interp::initializer(&frame, i, &x);
                let node = self.for_binding(interp, &frame, i, |p, interp| p.walk(interp, inner, &env))?;
                // (what is evaluated whole is held once for all already, by its binding)
                if !self.twice.contains(&at) {
                    return Ok(node);
                }
                let shared = Rc::new(RefCell::new(Shared::Of(node)));
                self.shared.insert(at, Rc::clone(&shared));
                Ok(Node::Shared(shared))
            }
            Expr::Let(bindings, body) => {
                let frame = match self.frames.get(&Rc::as_ptr(bindings)) {
                    Some(frame) => Rc::clone(frame),
                    None => interp.lazy_frame(bindings, env),
                };
                self.frames.insert(Rc::as_ptr(bindings), Rc::clone(&frame));
                self.walk(interp, body, &Some(frame))
            }
            Expr::Call(fe, args) => {
                let named = matches!(&**fe, Expr::Ident(n) if n.contains('.'));
                let f = match named {
                    true => interp.eval(fe, env)?,
                    false => Value::Null,
                };
                let name = builtin(&f).unwrap_or("");
                match self.call(interp, f, name, args, env)? {
                    Some(node) => Ok(node),
                    None => {
                        self.names(interp, e, env)?;
                        Ok(self.base(e, env))
                    }
                }
            }
            e => {
                self.names(interp, e, env)?;
                Ok(self.base(e, env))
            }
        }
    }

    /// The node of a call of the library function `f`; `None`: its value is evaluated whole.
    fn call(
        &mut self,
        interp: &mut Interp,
        f: Value,
        name: &'static str,
        args: &[Expr],
        env: &Env,
    ) -> Planned<Option<Node>> {
        if !is_table_function(&f) {
            return Ok(None);
        }
        let rest = |from: usize| args.iter().skip(from).collect::<Vec<_>>();
        match (name, args) {
            ("Csv.Document", _) => {
                for a in args {
                    self.names(interp, a, env)?;
                }
                let Some(file) = CsvFile::of(interp, &f, args, env)? else {
                    return Ok(None);
                };
                self.bytes = self.bytes.saturating_add(file.size());
                let stage = self.stage();
                Ok(Some(Node::Csv {
                    stage,
                    file: Box::new(file),
                    promote: None,
                }))
            }
            ("Parquet.Document", [file, options @ ..]) => {
                let vals = self.values(interp, &options.iter().collect::<Vec<_>>(), env)?;
                if !vals.iter().all(Value::is_null) {
                    return Ok(None);
                }
                self.names(interp, file, env)?;
                let file = interp.eval(file, env)?;
                let Value::Binary(b) = &file else { return Ok(None) };
                if b.file_path().is_none() {
                    return Ok(None);
                }
                let Some(open) = lib::parquet::Columnar::of(interp, &file, Some(PIECE_ROWS))? else {
                    return Ok(None);
                };
                self.bytes = self.bytes.saturating_add(open.bytes() as u64);
                let stage = self.stage();
                Ok(Some(Node::Parquet {
                    stage,
                    f,
                    file,
                    names: open.names().map(Rc::from).collect(),
                    keep: None,
                }))
            }
            ("DeltaLake.Table", [folder, options @ ..]) if !self.connected => {
                let at: *const Expr = folder;
                let opened = match self.deltas.get(&at) {
                    Some(opened) => opened.clone(),
                    None => {
                        let mut vals = self.values(interp, &[folder], env)?;
                        vals.extend(self.values(interp, &options.iter().collect::<Vec<_>>(), env)?);
                        let table = Rc::new(lib::delta::Opened::of(interp, &vals)?);
                        self.deltas.insert(at, (vals.clone(), Rc::clone(&table)));
                        (vals, table)
                    }
                };
                self.names(interp, folder, env)?;
                let (args, table) = opened;
                self.bytes = self.bytes.saturating_add(table.bytes().saturating_mul(3));
                let stage = self.stage();
                Ok(Some(Node::Delta {
                    stage,
                    f,
                    args,
                    table,
                    keep: None,
                    files: None,
                }))
            }
            ("Table.Combine", [Expr::List(items), columns @ ..]) if !items.is_empty() => {
                let one = |i: &ListItem| match i {
                    ListItem::One(e) => Some(e.clone()),
                    ListItem::Range(..) => None,
                };
                let Some(items) = items.iter().map(one).collect::<Option<Vec<_>>>() else {
                    return Ok(None);
                };
                let columns = self.values(interp, &columns.iter().collect::<Vec<_>>(), env)?;
                let mut of = Vec::with_capacity(items.len());
                for e in &items {
                    of.push(self.walk(interp, e, env)?);
                }
                if self.connected {
                    // (put together by the source when it can, else by the evaluator)
                    let tables = of.iter().map(|n| match n {
                        Node::Remote { v, .. } => Some(v.clone()),
                        _ => None,
                    });
                    let Some(tables) = tables.collect::<Option<Vec<_>>>() else {
                        return Ok(None);
                    };
                    let mut args = vec![Value::list(tables)];
                    args.extend(columns);
                    let taken = remote::taken(interp, &f, &args)?;
                    let stage = self.stage();
                    return Ok(taken.map(|v| Node::Remote {
                        stage,
                        v,
                        of: self.step,
                    }));
                }
                let step = self.step(f, name, columns, Carry::Alone);
                Ok(Some(Node::Combine { step, of }))
            }
            ("Table.NestedJoin" | "Table.Join", [left, lk, right, others @ ..]) => {
                let nested = name == "Table.NestedJoin";
                let mut vals = self.values(interp, &[lk], env)?;
                vals.extend(self.values(interp, &others.iter().collect::<Vec<_>>(), env)?);
                // (an algorithm or a comparer after the kind is the evaluator's)
                let kind_at = if nested { 3 } else { 2 };
                if vals.iter().skip(kind_at + 1).any(|v| !v.is_null()) {
                    return Ok(None);
                }
                let kind = match vals.get(kind_at) {
                    None | Some(Value::Null) if !nested => 0,
                    kind => lib::table::join_kind(kind.unwrap_or(&Value::Null))?,
                };
                let left = self.walk(interp, left, env)?;
                let right = self.walk(interp, right, env)?;
                // two tables of a source: it joins them when it can
                if let (Node::Remote { stage, v: l, .. }, Node::Remote { v: r, .. }) = (&left, &right) {
                    let mut args = vec![l.clone()];
                    args.extend(vals.first().cloned());
                    args.push(r.clone());
                    args.extend(vals.iter().skip(1).cloned());
                    if let Some(v) = remote::taken(interp, &f, &args)? {
                        return Ok(Some(Node::Remote {
                            stage: *stage,
                            v,
                            of: self.step,
                        }));
                    }
                }
                let by = Joining {
                    stage: self.stage(),
                    f,
                    nested,
                    args: vals,
                    kind,
                    then: None,
                };
                Ok(Some(Node::Join(Box::new(Join {
                    by,
                    left,
                    right,
                    read: None,
                }))))
            }
            (_, [input, ..]) => {
                let carry = |vals: &[Value]| Self::carry(name, vals);
                let known = matches!(
                    name,
                    "Table.PromoteHeaders"
                        | "Table.Group"
                        | "Table.Distinct"
                        | "Table.AddIndexColumn"
                        | "Table.Skip"
                        | "Table.RemoveFirstN"
                        | "Table.FillDown"
                );
                let known = known || ROW_WISE.contains(&name) || WHOLE.contains(&name);
                if !known && !self.connected {
                    return Ok(None);
                }
                self.buffered |= name == "Table.Buffer";
                let vals = self.values(interp, &rest(1), env)?;
                let of = match self.walk(interp, input, env)? {
                    Node::Remote { stage, v, of } => {
                        let mut all = vec![v];
                        all.extend(vals.iter().cloned());
                        match remote::taken(interp, &f, &all)? {
                            Some(v) => {
                                return Ok(Some(Node::Remote {
                                    stage,
                                    v,
                                    of: self.step,
                                }));
                            }
                            None => Node::Remote {
                                stage,
                                v: all.swap_remove(0),
                                of,
                            },
                        }
                    }
                    of => of,
                };
                if !known {
                    return Ok(None);
                }
                if name == "Table.PromoteHeaders" {
                    let step = self.step(f, name, vals, Carry::Alone);
                    return Ok(Some(match of {
                        Node::Csv {
                            stage,
                            file,
                            promote: None,
                        } => Node::Csv {
                            stage,
                            file,
                            promote: Some(step),
                        },
                        of => Node::Step(
                            Step {
                                carry: Carry::Named(None),
                                ..step
                            },
                            Box::new(of),
                        ),
                    }));
                }
                let made = carry(&vals);
                let step = self.step(f, name, vals, Carry::Alone);
                Ok(Some(match (name, made) {
                    ("Table.Group", _) => Node::Group(step, Box::new(of)),
                    ("Table.Distinct", _) => Node::Distinct(step, Box::new(of)),
                    (_, Some(carry)) => self.over(Step { carry, ..step }, of),
                    (_, None) => Node::Whole(step, Box::new(of)),
                }))
            }
            _ => Ok(None),
        }
    }

    /// What the step `name` of arguments `vals` keeps from piece to piece; `None`: it takes every row at once.
    fn carry(name: &str, vals: &[Value]) -> Option<Carry> {
        let whole = |v: Option<&Value>, none: f64| match v {
            None | Some(Value::Null) => Some(none),
            Some(Value::Number(n)) => Some(n.f()).filter(|x| x.fract() == 0.0 && x.abs() < 1e9),
            _ => None,
        };
        match name {
            // the names of the columns are given, not found in the texts
            "Table.SplitColumn" => vals.get(2).filter(|v| !v.is_null()).map(|_| Carry::Alone),
            "Table.AddIndexColumn" => {
                whole(vals.get(1), 0.0)?;
                whole(vals.get(2), 1.0)?;
                Some(Carry::Index(0))
            }
            "Table.Skip" | "Table.RemoveFirstN" => {
                let n = whole(vals.first(), 1.0).filter(|n| *n >= 0.0)?;
                Some(Carry::Skip(n as usize))
            }
            "Table.FillDown" => Some(Carry::Fill(None)),
            name => ROW_WISE.contains(&name).then_some(Carry::Alone),
        }
    }

    /// The step over the node `of`.
    fn over(&mut self, step: Step, mut of: Node) -> Node {
        // the column of a merge that this step takes the place of
        let of_join = match (&mut of, step.args.first(), step.args.get(1)) {
            (Node::Join(j), ..) if j.by.then.is_some() => None,
            (Node::Join(j), Some(Value::Text(c)), Some(Value::List(fields)))
                if step.name == "Table.ExpandTableColumn" && j.by.names(c) =>
            {
                let text = |v: &Value| match v {
                    Value::Text(t) => Some(Rc::clone(t)),
                    _ => None,
                };
                fields.iter().map(text).collect::<Option<Vec<_>>>()
            }
            (Node::Join(j), Some(removed), None) if step.name == "Table.RemoveColumns" => {
                let names = lib::names(removed).unwrap_or_default();
                names.iter().any(|c| j.by.names(c)).then(Vec::new)
            }
            _ => None,
        };
        if let (Node::Join(j), Some(read)) = (&mut of, of_join) {
            j.read = Some(read);
            j.by.then = Some(step);
            return of;
        }
        let alone = matches!(step.carry, Carry::Alone);
        match of {
            Node::Files {
                base,
                mut steps,
                first,
            } if alone => {
                steps.push(step);
                Node::Files { base, steps, first }
            }
            of if alone && step.name == "Table.ExpandTableColumn" => match self.listed(&step, of) {
                Ok((base, mut steps)) => {
                    self.files = true;
                    steps.push(step);
                    Node::Files {
                        base: Box::new(base),
                        steps,
                        first: None,
                    }
                }
                Err(of) => Node::Step(step, Box::new(of)),
            },
            of => Node::Step(step, Box::new(of)),
        }
    }

    /// The table and the steps between it and `expand`, when one of these adds the column it expands to a table
    /// evaluated whole.
    fn listed(&self, expand: &Step, of: Node) -> Result<(Node, Vec<Step>), Node> {
        fn is(node: &Node, column: &str) -> bool {
            match node {
                Node::Step(s, below) if matches!(s.carry, Carry::Alone) => {
                    let adds = s.name == "Table.AddColumn"
                        && matches!(s.args.first(), Some(Value::Text(t)) if **t == *column);
                    match (adds, &**below) {
                        (true, Node::Base { .. }) => true,
                        (true, below) => over_base(below),
                        (false, below) => is(below, column),
                    }
                }
                _ => false,
            }
        }
        fn over_base(node: &Node) -> bool {
            match node {
                Node::Base { .. } => true,
                Node::Step(s, below) => matches!(s.carry, Carry::Alone) && over_base(below),
                _ => false,
            }
        }
        let Some(Value::Text(column)) = expand.args.first() else {
            return Err(of);
        };
        if !is(&of, column) {
            return Err(of);
        }
        let (mut steps, mut node) = (Vec::new(), of);
        while let Node::Step(s, below) = node {
            steps.push(s);
            node = *below;
        }
        steps.reverse();
        Ok((node, steps))
    }
}

/// The names of the columns of the table a function makes of a file the evaluator may not hold (*Combine files* asks
/// them of the first file of a folder): those of its first rows. `None`: it is of no such file.
fn large_names(interp: &mut Interp, called: &Expr, given: &[Expr], env: &Env) -> Option<Value> {
    /// Whether `e` only looks a value up (so that reading it here and again as the step it is costs nothing).
    fn looked_up(e: &Expr) -> bool {
        match e {
            Expr::Ident(_) | Expr::Const(_) => true,
            Expr::Field(of, ..) | Expr::Item(of, ..) => looked_up(of),
            _ => false,
        }
    }
    if given.is_empty() || !looked_up(called) || !given.iter().all(looked_up) {
        return None;
    }
    // (an error is the evaluator's to raise, where it stands)
    let args = given.iter().map(|a| interp.eval(a, env));
    let args = args.collect::<Result<Vec<_>, _>>().ok()?;
    if !args.iter().any(|v| super::too_large_file(interp, v)) {
        return None;
    }
    let f = interp.eval(called, env).ok()?;
    let (node, _) = of_call(interp, &f, args)?;
    let t = super::head_of(interp, node)?;
    let names = t.columns.iter().map(|c| Value::Text(Rc::clone(&c.name)));
    Some(Value::list(names.collect()))
}

/// The tree of what the function `f` gives of the values `args`: its body, and the body of the function that calls in
/// turn (the one *Combine files* makes of a file), as steps of the file they read. `None`: there is no such tree, or
/// it is not one of a file read in pieces.
pub(super) fn of_call(interp: &mut Interp, f: &Value, mut args: Vec<Value>) -> Option<(Node, Planner)> {
    /// Most functions that call one another.
    const MAX_CALLS: usize = 8;
    let mut f = f.plain().clone();
    for _ in 0..MAX_CALLS {
        let Value::Function(func) = &f else { return None };
        let Func::Closure { params, body, env } = &**func else {
            return None;
        };
        // (an argument that is not what its parameter asks is the evaluator's to refuse)
        let taken = |(p, v): (&Param, &Value)| p.ty.as_ref().is_none_or(|t| conforms(v, t));
        if params.len() != args.len() || !params.iter().zip(&args).all(taken) {
            return None;
        }
        let scope: Env = Some(Rc::new(Frame::of_values(
            params.iter().map(|p| Rc::clone(&p.name)).collect(),
            args,
            env.clone(),
        )));
        if let Expr::Call(called, given) = &**body
            && let Ok(next) = interp.eval(called, &scope)
            && matches!(next.plain(), Value::Function(n) if matches!(&**n, Func::Closure { .. }))
        {
            args = given
                .iter()
                .map(|a| interp.eval(a, &scope))
                .collect::<Result<_, _>>()
                .ok()?;
            f = next.plain().clone();
            continue;
        }
        let mut p = Planner::default();
        for _ in 0..16 {
            p = Planner {
                whole: p.whole,
                twice: p.twice,
                frames: p.frames,
                heads: p.heads,
                deltas: p.deltas,
                ..Planner::default()
            };
            match p.walk(interp, body, &scope) {
                Ok(node) => return (p.bytes > 0).then_some((node, p)),
                Err(Unplanned::Again) => {}
                Err(Unplanned::Other) => return None,
            }
        }
        return None;
    }
    None
}

/// Whether `name` is one of the functions that read or write what is said of a value, or its type.
fn of_metadata(name: &str) -> bool {
    name.starts_with("Value.") || name == "#shared"
}

/// Whether `name` is a function of a connector here.
fn function_of(interp: &Interp, env: &Env, name: &str) -> bool {
    blocks::unbound(interp, env, name) && interp.connectors.find(name).is_some()
}

/// Whether evaluating `e` reads no row: a table a connector's function navigates to, by the items and the rows of its
/// lists of tables.
fn navigates(interp: &Interp, e: &Expr, env: &Env) -> bool {
    let (mut e, mut env) = (Rc::new(e.clone()), env.clone());
    let mut chosen = false;
    for _ in 0..MAX_DEPTH {
        e = match &*e {
            Expr::Field(x, ..) | Expr::Item(x, ..) => {
                chosen = true;
                Rc::new((**x).clone())
            }
            Expr::Ident(name) => {
                let Some((frame, i)) = interp.pending(&env, name) else {
                    // (a step navigated to before)
                    return matches!(interp.known(&env, name), Some(Value::Remote(_)));
                };
                let Some(x) = Interp::pending_expr(&frame, i) else {
                    return false;
                };
                let (inner, scope) = Interp::initializer(&frame, i, &x);
                let inner = Rc::new(inner.clone());
                env = scope;
                inner
            }
            Expr::Call(f, args) => {
                let Expr::Ident(name) = &**f else { return false };
                if function_of(interp, &env, name) {
                    return true;
                }
                match args.first() {
                    Some(x) if chosen && **name == *"Table.SelectRows" => Rc::new(x.clone()),
                    _ => return false,
                }
            }
            _ => return false,
        };
    }
    false
}

/// The tree of `e`, a query of connectors alone, each step taken by the source that can; `None`: the evaluator
/// evaluates it.
pub(super) fn of_connector(e: &Expr, interp: &mut Interp) -> Option<(Node, Planner)> {
    if interp.by_rows || interp.describes || !interp.prefix_ok() {
        return None;
    }
    let asks_metadata = names_connector(e, interp)?;
    let counted = interp.counted();
    let mut p = Planner::default();
    for _ in 0..16 {
        p = Planner {
            whole: p.whole,
            twice: p.twice,
            frames: p.frames,
            heads: p.heads,
            deltas: p.deltas,
            connected: true,
            asks_metadata,
            ..Planner::default()
        };
        // (what a tree that is not kept looked up is not read by the steps of the next one, nor by the evaluator, whose
        // requests the privacy firewall would judge beside it)
        let before = interp.firewall.as_mut().map(|fw| fw.try_apart());
        let walked = p.walk(interp, e, &None);
        let kept = walked.as_ref().is_ok_and(|n| !matches!(n, Node::Base { .. }));
        if let (Some(before), Some(fw), false) = (before, interp.firewall.as_mut(), kept) {
            fw.tried(before, false);
        }
        match walked {
            Ok(node) => return Some((node, p)),
            Err(Unplanned::Again) => {}
            Err(Unplanned::Other) => break,
        }
    }
    interp.set_counted(counted);
    None
}

/// Whether `e` and the bindings it reads name a function of a connector, and neither files nor a function that is not
/// the same each time: whether they name one of [`of_metadata`] too.
fn names_connector(e: &Expr, interp: &Interp) -> Option<bool> {
    let (mut found, mut metadata) = (false, false);
    let mut seen: HashSet<*const Expr> = HashSet::new();
    let mut todo: Vec<(Rc<Expr>, Env)> = vec![(Rc::new(e.clone()), None)];
    while let Some((e, env)) = todo.pop() {
        for r in free_references(&e, &[]) {
            if let Some((frame, i)) = interp.pending(&env, &r.name) {
                if let Some(x) = Interp::pending_expr(&frame, i)
                    && seen.insert(Rc::as_ptr(&x))
                {
                    todo.push((x, Some(frame)));
                }
                continue;
            }
            let files = matches!(&*r.name, "File.Contents" | "Folder.Files" | "Folder.Contents");
            if files || r.name == "Expression.Evaluate" || DRAWN.contains(&r.name.as_str()) {
                return None;
            }
            metadata |= of_metadata(&r.name);
            found |= function_of(interp, &env, &r.name);
        }
    }
    found.then_some(metadata)
}

/// Whether `e` and the bindings it reads name a function of files, and none but those that give the same however
/// often they are called and send nothing to a connector: whether they name one of [`of_metadata`] too.
fn reads_files(e: &Expr, env: &Env, interp: &Interp) -> Option<bool> {
    let (mut found, mut metadata) = (false, false);
    let mut seen: HashSet<*const Expr> = HashSet::new();
    let mut todo: Vec<(Rc<Expr>, Env)> = vec![(Rc::new(e.clone()), env.clone())];
    while let Some((e, env)) = todo.pop() {
        for r in free_references(&e, &[]) {
            if let Some((frame, i)) = interp.pending(&env, &r.name) {
                if let Some(x) = Interp::pending_expr(&frame, i)
                    && seen.insert(Rc::as_ptr(&x))
                {
                    todo.push((x, Some(frame)));
                }
                continue;
            }
            if !blocks::unbound(interp, &env, &r.name) {
                if let Some(v) = interp.known(&env, &r.name)
                    && let Value::Function(f) = v.plain()
                    && let Func::Closure { body, env, .. } = &**f
                    && seen.insert(Rc::as_ptr(body))
                {
                    todo.push((Rc::clone(body), env.clone()));
                }
                continue;
            }
            if r.name.starts_with('#')
                && !matches!(
                    &*r.name,
                    "#date"
                        | "#datetime"
                        | "#datetimezone"
                        | "#duration"
                        | "#table"
                        | "#time"
                        | "#infinity"
                        | "#nan"
                        | "#binary"
                )
                || r.name == "Expression.Evaluate"
                || DRAWN.contains(&r.name.as_str())
                || interp.connectors.find(&r.name).is_some()
            {
                return None;
            }
            metadata |= of_metadata(&r.name);
            found |= matches!(&*r.name, "File.Contents" | "Folder.Files" | "Folder.Contents");
        }
    }
    found.then_some(metadata)
}

/// The tree of `e`; `None` when it is as well evaluated whole. `min`: the fewest bytes of files worth it.
pub(super) fn plan(
    e: &Expr,
    env: &Env,
    interp: &mut Interp,
    min: u64,
    narrow: u64,
) -> Option<(Node, Planner)> {
    if interp.by_rows || interp.describes || !interp.prefix_ok() {
        return None;
    }
    let asks_metadata = reads_files(e, env, interp)?;
    let counted = interp.counted();
    let made = plan_of(e, env, interp, (min, narrow), asks_metadata);
    if made.is_none() {
        // the evaluator counts them again
        interp.set_counted(counted);
    }
    made
}

fn plan_of(
    e: &Expr,
    env: &Env,
    interp: &mut Interp,
    (min, narrow): (u64, u64),
    asks_metadata: bool,
) -> Option<(Node, Planner)> {
    let mut p = Planner::default();
    for _ in 0..16 {
        p = Planner {
            whole: p.whole,
            twice: p.twice,
            frames: p.frames,
            heads: p.heads,
            deltas: p.deltas,
            asks_metadata,
            ..Planner::default()
        };
        let mut node = match p.walk(interp, e, env) {
            Ok(node) => node,
            Err(Unplanned::Again) => continue,
            Err(Unplanned::Other) => return None,
        };
        let large = p.files || (p.bytes > 0 && p.bytes >= min);
        let worth = large || (p.bytes >= narrow && reads_few_columns(&mut node, interp));
        return worth.then_some((node, p));
    }
    None
}

/// Leaves out of a Delta table the data files that no row a filter above it keeps is in. `above`: the filters met on
/// the way down, each with the names of the columns that are still, there, those of the table under it.
fn leave_files(node: &mut Node, interp: &mut Interp, above: &mut Vec<Condition>) {
    match node {
        Node::Delta { table, files, .. } => {
            let names = table.names();
            for (_, own) in above.iter_mut() {
                own.retain(|n| names.contains(n));
            }
            // (an error is the evaluation's to tell)
            if let Ok(some @ Some(_)) = lib::delta_prune::kept(interp, table, above) {
                *files = some;
            }
        }
        Node::Step(step, of) => {
            let text = |v: Option<&Value>| match v {
                Some(Value::Text(t)) => vec![Rc::clone(t)],
                _ => Vec::new(),
            };
            // the names the step gives other values to; `None`: any
            let changed = match step.name {
                "Table.SelectRows" => {
                    let columns = names_of(of);
                    if let (Some(f), Some(columns)) = (step.args.first(), columns) {
                        above.push((f.clone(), columns));
                    }
                    Some(Vec::new())
                }
                "Table.SelectColumns" | "Table.RemoveColumns" | "Table.ReorderColumns" => Some(Vec::new()),
                "Table.AddColumn" | "Table.DuplicateColumn" => Some(text(
                    step.args.get(usize::from(step.name == "Table.DuplicateColumn")),
                )),
                "Table.TransformColumnTypes" => step.args.first().and_then(|v| {
                    let pairs = lib::table::pairs(v).ok()?;
                    Some(pairs.iter().flat_map(|p| text(p.first())).collect())
                }),
                _ => None,
            };
            match changed {
                Some(changed) => {
                    for (_, names) in above.iter_mut() {
                        names.retain(|n| !changed.contains(n));
                    }
                }
                None => above.clear(),
            }
            leave_files(of, interp, above);
        }
        Node::Whole(_, of) | Node::Group(_, of) | Node::Distinct(_, of) => {
            leave_files(of, interp, &mut Vec::new())
        }
        Node::Combine { of, .. } => of
            .iter_mut()
            .for_each(|n| leave_files(n, interp, &mut Vec::new())),
        Node::Join(j) => {
            leave_files(&mut j.left, interp, &mut Vec::new());
            leave_files(&mut j.right, interp, &mut Vec::new());
        }
        Node::Shared(of) => {
            if let Shared::Of(node) = &mut *of.borrow_mut() {
                leave_files(node, interp, &mut Vec::new());
            }
        }
        Node::Csv { .. }
        | Node::Parquet { .. }
        | Node::Remote { .. }
        | Node::Base { .. }
        | Node::Files { .. } => {}
    }
}

/// The names of the columns of `node`, of a Delta table through steps that keep its rows' values; those a step adds or
/// renames may lack: a name not said is one nothing is known of.
fn names_of(node: &Node) -> Option<Vec<Rc<str>>> {
    match node {
        Node::Delta { table, .. } => Some(table.names()),
        Node::Step(_, of) => names_of(of),
        _ => None,
    }
}

/// Leaves unread what the steps above a file say they do not need: the data files of a Delta table, columns.
pub(super) fn prune(node: &mut Node, interp: &mut Interp) {
    leave_files(node, interp, &mut Vec::new());
    leave_columns(node, interp);
}

/// Whether the steps leave at least half the columns of each Parquet file unread: the evaluator, which reads them all,
/// takes longer however small the files are.
fn reads_few_columns(node: &mut Node, interp: &mut Interp) -> bool {
    prune(node, interp);
    let mut found = false;
    let mut todo = vec![&*node];
    while let Some(node) = todo.pop() {
        match node {
            Node::Parquet { names, keep, .. } => {
                let read = keep.as_ref().map_or(names.len(), Vec::len);
                if read.saturating_mul(2) > names.len() {
                    return false;
                }
                found = true;
            }
            Node::Step(_, of) | Node::Whole(_, of) | Node::Group(_, of) | Node::Distinct(_, of) => {
                todo.push(of)
            }
            Node::Combine { of, .. } => todo.extend(of),
            Node::Join(j) => todo.extend([&j.left, &j.right]),
            _ => return false,
        }
    }
    found
}

/// Reads of a Parquet file or a Delta table the columns the steps above it use, when each step between says which it reads.
fn leave_columns(node: &mut Node, interp: &Interp) {
    if let Node::Step(..) = node
        && let Some(names) = names_under(node)
    {
        narrow(node, &names, names.clone());
        return;
    }
    match node {
        Node::Group(step, of) => {
            let mut called = vec![Value::Null];
            called.extend(step.args.iter().cloned());
            if let Some(names) = names_under(of) {
                let t = lib::table::of_names(&names);
                if let Some(places) = lib::totals::columns_read(interp, &t, &called) {
                    let read = places.iter().filter_map(|&c| names.get(c).cloned()).collect();
                    narrow(of, &names, read);
                    return;
                }
            }
            leave_columns(of, interp);
        }
        Node::Step(_, of) | Node::Whole(_, of) | Node::Distinct(_, of) => leave_columns(of, interp),
        Node::Combine { of, .. } => of.iter_mut().for_each(|n| leave_columns(n, interp)),
        Node::Join(j) => {
            leave_columns(&mut j.left, interp);
            leave_columns(&mut j.right, interp);
        }
        Node::Csv { .. }
        | Node::Parquet { .. }
        | Node::Delta { .. }
        | Node::Remote { .. }
        | Node::Base { .. }
        | Node::Shared(_)
        | Node::Files { .. } => {}
    }
}

/// The names of the columns of `node`, a Parquet file through steps that say them; `None` for any other.
fn names_under(node: &Node) -> Option<Vec<Rc<str>>> {
    match node {
        Node::Parquet { names, .. } => Some(names.clone()),
        Node::Delta { table, .. } => Some(table.names()),
        Node::Step(step, of) => {
            let mut names = names_under(of)?;
            match (step.name, step.args.as_slice()) {
                ("Table.SelectRows", [_]) => {}
                ("Table.AddColumn", [Value::Text(n), ..]) => names.push(Rc::clone(n)),
                ("Table.SelectColumns", [v]) => names = lib::names(v).ok()?,
                ("Table.RemoveColumns", [v]) => {
                    let gone = lib::names(v).ok()?;
                    gone.iter().all(|n| names.contains(n)).then_some(())?;
                    names.retain(|n| !gone.contains(n));
                }
                ("Table.TransformColumnTypes", [v] | [v, Value::Null]) => {
                    let known = lib::table::pairs(v).ok()?;
                    let text =
                        |p: &Vec<Value>| matches!(p.first(), Some(Value::Text(n)) if names.contains(n));
                    known.iter().all(text).then_some(())?;
                }
                _ => return None,
            }
            // a name that is there twice, or not at all, is the evaluator's to refuse
            let mut once = HashSet::new();
            names.iter().all(|n| once.insert(n.clone())).then_some(names)
        }
        _ => None,
    }
}

/// Leaves out of `node`, whose columns are `names`, those that are not in `read`.
fn narrow(node: &mut Node, names: &[Rc<str>], read: Vec<Rc<str>>) {
    match node {
        Node::Parquet { keep, .. } | Node::Delta { keep, .. } => {
            let places = (0..).zip(names).filter(|(_, n)| read.contains(n));
            let places: Vec<usize> = places.map(|(i, _)| i).collect();
            // (a table without a column has no rows)
            if !places.is_empty() {
                *keep = Some(places);
            }
        }
        Node::Step(step, of) => {
            let mut read = read;
            let mut below: Vec<Rc<str>> = names.to_vec();
            match step.name {
                "Table.SelectRows" => {
                    let t = lib::table::of_names(names);
                    match step.args.first().and_then(|f| blocks::fields_read(f, &t)) {
                        Some(used) => read.extend(marked(names, &used)),
                        None => return,
                    }
                }
                "Table.AddColumn" => {
                    below.pop();
                    let t = lib::table::of_names(&below);
                    match step.args.get(1).and_then(|f| blocks::fields_read(f, &t)) {
                        Some(used) => read.extend(marked(&below, &used)),
                        None => return,
                    }
                    let added = names.last();
                    read.retain(|n| Some(n) != added);
                }
                "Table.TransformColumnTypes" => {
                    let Some(Ok(pairs)) = step.args.first().map(lib::table::pairs) else {
                        return;
                    };
                    let kept = pairs
                        .into_iter()
                        .filter(|p| matches!(p.first(), Some(Value::Text(n)) if read.contains(n)));
                    if let Some(a) = step.args.first_mut() {
                        *a = Value::list(kept.map(Value::list).collect());
                    }
                }
                "Table.SelectColumns" => {
                    let kept = names.iter().filter(|n| read.contains(n)).cloned();
                    if let Some(a) = step.args.first_mut() {
                        *a = Value::list(kept.map(Value::Text).collect());
                    }
                    match names_under(of) {
                        Some(under) => below = under,
                        None => return,
                    }
                }
                "Table.RemoveColumns" => {
                    match names_under(of) {
                        Some(under) => below = under,
                        None => return,
                    }
                    // (`MissingField.Ignore`: those not read are not there to remove)
                    step.args.push(Value::num(1.0));
                }
                _ => return,
            }
            narrow(of, &below, read);
        }
        _ => {}
    }
}

fn marked(names: &[Rc<str>], used: &[bool]) -> Vec<Rc<str>> {
    let used = names.iter().zip(used).filter(|(_, u)| **u);
    used.map(|(n, _)| Rc::clone(n)).collect()
}
