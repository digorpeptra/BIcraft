//! Metadata records on values (`x meta [a = 1]`, `Value.Metadata`): how a value holds one, and how
//! the values inside a list, a record or a table keep theirs.
//!
//! Role: convert value
//!
//! A value with metadata is a [`Value::Described`] around the plain value. It holds the metadata of
//! the items of a list, record or table beside them, so the plain value never has a described one
//! inside: a function that gets the plain value ([`Value::bare`]) reads it as if nothing had
//! metadata, and values without metadata cost nothing. Only the evaluator (`eval`) and the few
//! library functions that pass values along without reading them ([`Meta`]) see described values;
//! those get the items with their metadata in place ([`Value::woven`]) and give a result that
//! [`Value::gathered`] takes apart again.

use std::collections::BTreeMap;
use std::rc::Rc;

use super::ast::{BinOp, Expr, Handler, ListItem};
use super::eval::{Env, Interp};
use super::held::let_go;
use super::value::{Func, MType, Record, Table, TypeExt, Value};

/// What a library function gets of its arguments' metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Meta {
    /// Nothing: it reads plain values and makes a new one.
    Dropped,
    /// The values as they are (`Value.Metadata` and its like).
    Whole,
    /// It moves the items of its lists and records without reading them: they keep their metadata;
    /// so do the arguments at these positions, which it passes along.
    Items(&'static [usize]),
    /// [`Meta::Items`] of its first argument, whose items it also compares ([`Value::plain`]); the
    /// others are plain, but those at these positions, which it passes along.
    First(&'static [usize]),
    /// [`Meta::First`] of the lists or records in its first argument.
    Nested,
    /// Nothing but the type given to a function (`Value.Type`).
    Given,
    /// It moves the rows or columns of the table in its first argument, or gives its rows to a
    /// function: it gets that table with the metadata of its cells, the other arguments plain.
    Cells,
    /// It makes a table's cells from the rows (lists or records) of this argument.
    Rows(usize),
}

/// The metadata of a value's items, by position: an item of a list, a field of a record, a cell of a
/// table (its row times the number of columns, plus its column). Each is a [`Value::Described`].
pub(crate) type Items = BTreeMap<usize, Value>;

/// A value and its metadata.
#[derive(Debug)]
pub(crate) struct Described {
    /// Never described, nor anything inside it.
    pub value: Value,
    /// Its own metadata, a record with a field at least; `None`: none.
    meta: Option<Value>,
    items: Items,
    /// The type `Value.ReplaceType` gave a function: beside it, so that what calls or reads the
    /// function meets the one written.
    given: Option<Rc<MType>>,
}

/// Metadata may hold a value whose metadata holds another, as deep as an evaluation is long.
impl Drop for Described {
    fn drop(&mut self) {
        let value = std::mem::replace(&mut self.value, Value::Null);
        let_go((value, self.meta.take(), std::mem::take(&mut self.items)));
    }
}

impl Value {
    /// The value without the metadata of it and its items.
    pub fn bare(self) -> Value {
        match self {
            Value::Described(d) => d.value.clone(),
            v => v,
        }
    }

    /// [`Value::bare`] of a borrowed value.
    pub fn plain(&self) -> &Value {
        match self {
            Value::Described(d) => &d.value,
            v => v,
        }
    }

    fn items(&self) -> Option<&Items> {
        match self {
            Value::Described(d) if !d.items.is_empty() => Some(&d.items),
            _ => None,
        }
    }

    /// Whether an item of the value has metadata.
    pub fn has_described_items(&self) -> bool {
        self.items().is_some()
    }

    fn with(value: Value, meta: Option<Value>, items: Items) -> Value {
        Self::with_given(value, meta, items, None)
    }

    fn with_given(value: Value, meta: Option<Value>, items: Items, given: Option<Rc<MType>>) -> Value {
        if meta.is_none() && items.is_empty() && given.is_none() {
            value
        } else {
            Value::Described(Rc::new(Described {
                value,
                meta,
                items,
                given,
            }))
        }
    }

    /// The function with the type `ty`, without its metadata.
    pub fn given(self, ty: MType) -> Value {
        Self::with_given(self.bare(), None, Items::new(), Some(Rc::new(ty)))
    }

    /// The type [`Value::given`] put on a function.
    pub fn given_type(&self) -> Option<&MType> {
        match self {
            Value::Described(d) => d.given.as_deref(),
            _ => None,
        }
    }

    /// The type value `t`, with the metadata it had when it was made a part of another type.
    pub fn type_part(mut t: MType) -> Value {
        let Some(meta) = t.ext.as_ref().and_then(|e| e.meta.clone()) else {
            return Value::ty(t);
        };
        let ext = TypeExt {
            meta: None,
            ..t.ext()
        };
        t.ext = (!ext.is_empty()).then(|| Rc::new(ext.into()));
        Value::ty(t).with_metadata(meta)
    }

    /// The type of a type value, its metadata kept in it, to be a part of another type or the type of
    /// a function; `None` for any other value.
    pub fn as_type_part(&self) -> Option<MType> {
        let Value::Type(t) = self.plain() else {
            return None;
        };
        let t = (**t).clone();
        Some(match self {
            Value::Described(d) if d.meta.is_some() => t.with_ext(|e| e.meta.clone_from(&d.meta)),
            _ => t,
        })
    }

    /// The metadata record; an empty one when the value has none.
    pub fn metadata(&self) -> Value {
        let own = match self {
            Value::Described(d) => d.meta.as_ref(),
            _ => None,
        };
        let own = own.or_else(|| match self.plain() {
            Value::Binary(b) => b.metadata.as_ref(),
            _ => None,
        });
        own.cloned().unwrap_or_else(|| Value::record(Vec::new()))
    }

    /// The value with `meta`, a record, in place of its metadata; its items keep theirs.
    pub fn with_metadata(self, meta: Value) -> Value {
        let (value, items, given) = match self {
            Value::Described(d) => (d.value.clone(), d.items.clone(), d.given.clone()),
            v => (v, Items::new(), None),
        };
        // a web answer's own metadata is replaced too
        let value = match &value {
            Value::Binary(b) if b.metadata.is_some() => match b.undescribed() {
                Some(b) => Value::Binary(Rc::new(b)),
                None => value,
            },
            _ => value,
        };
        let some = matches!(meta.plain(), Value::Record(r) if !r.values.is_empty());
        Value::with_given(value, some.then_some(meta), items, given)
    }

    /// The items of a list or record with their metadata in place, for a function that only moves
    /// them; the value's own metadata is dropped.
    pub fn woven(&self) -> Value {
        let Some(items) = self.items() else {
            return self.plain().clone();
        };
        let put = |values: &[Value]| -> Vec<Value> {
            let mut out = values.to_vec();
            for (i, item) in items {
                if let Some(slot) = out.get_mut(*i) {
                    *slot = item.clone();
                }
            }
            out
        };
        match self.plain() {
            Value::List(l) => Value::list(put(l)),
            Value::Record(r) => Value::Record(Rc::new(Record {
                names: Rc::clone(&r.names),
                values: put(&r.values).into(),
                view_error: r.view_error,
                ty: r.ty.clone(),
            })),
            v => v.clone(),
        }
    }

    /// The plain value of a [`Value::woven`] one: what an error about it holds.
    pub fn unwoven(&self) -> Value {
        self.clone().gathered().bare()
    }

    /// A list of lists or records whose items are [`Value::woven`] each.
    pub fn woven_twice(&self) -> Value {
        match self.woven() {
            Value::List(l) if self.has_described_items() => Value::list(l.iter().map(Value::woven).collect()),
            v => v,
        }
    }

    /// A list or record just made of values that may be described: the plain value, their metadata
    /// beside it.
    pub fn gathered(self) -> Value {
        let described = |values: &[Value]| values.iter().any(|v| matches!(v, Value::Described(_)));
        let take = |values: &[Value]| -> (Vec<Value>, Items) {
            let items = values
                .iter()
                .enumerate()
                .filter(|(_, v)| matches!(v, Value::Described(_)))
                .map(|(i, v)| (i, v.clone()))
                .collect();
            (values.iter().map(|v| v.plain().clone()).collect(), items)
        };
        match &self {
            Value::List(l) if described(l) => {
                let (values, items) = take(l);
                Value::with(Value::list(values), None, items)
            }
            Value::Record(r) if described(&r.values) => {
                let (values, items) = take(&r.values);
                let r = Record {
                    names: Rc::clone(&r.names),
                    values: values.into(),
                    view_error: r.view_error,
                    ty: r.ty.clone(),
                };
                Value::with(Value::Record(Rc::new(r)), None, items)
            }
            _ => self,
        }
    }

    /// `got`, read from this value's item `at`, with that item's metadata.
    pub fn described_item(&self, at: Option<usize>, got: Value) -> Value {
        at.and_then(|at| self.items()?.get(&at)).cloned().unwrap_or(got)
    }

    /// `got`, made of some of the value's items, with their metadata: `to` gives the position in it
    /// of the item at a position here, `None` when it is not there.
    pub fn described_items(&self, got: Value, to: impl Fn(usize) -> Option<usize>) -> Value {
        let Some(items) = self.items() else {
            return got;
        };
        let items = items
            .iter()
            .filter_map(|(at, v)| Some((to(*at)?, v.clone())))
            .collect();
        Value::with(got, None, items)
    }

    /// The value with its items' metadata, without its own.
    pub fn own_dropped(&self) -> Value {
        match self {
            Value::Described(d) => Value::with(d.value.clone(), None, d.items.clone()),
            v => v.clone(),
        }
    }

    /// `made`, the values of this table's row `row` in the order of its columns, with the metadata
    /// of its cells.
    pub fn described_row(&self, row: usize, made: Value) -> Value {
        let (Some(items), Value::Table(t)) = (self.items(), self.plain()) else {
            return made;
        };
        let start = cell(t, row, 0);
        let cells = items.range(start..cell(t, row.saturating_add(1), 0));
        let cells = cells
            .map(|(at, v)| (at.saturating_sub(start), v.clone()))
            .collect();
        Value::with(made, None, cells)
    }

    /// `made`, the values of this table's column `column` row by row, with the metadata of its cells.
    pub fn described_column(&self, column: usize, made: Value) -> Value {
        let Value::Table(t) = self.plain() else {
            return made;
        };
        let width = t.columns.len().max(1);
        self.described_items(made, |at| (at % width == column).then_some(at / width))
    }

    /// `made`, this table's rows `rows` in that order, with the metadata of their cells.
    pub fn describing_rows(&self, made: Value, rows: impl IntoIterator<Item = usize>) -> Value {
        let (Some(items), Value::Table(t)) = (self.items(), self.plain()) else {
            return made;
        };
        let mut cells = Items::new();
        for (to, from) in rows.into_iter().enumerate() {
            let start = cell(t, from, 0);
            for (at, v) in items.range(start..cell(t, from.saturating_add(1), 0)) {
                cells.insert(cell(t, to, at.saturating_sub(start)), v.clone());
            }
        }
        Value::with(made, None, cells)
    }

    /// `made`, a table of this one's rows, in the same order: `to` gives the place there of the
    /// column at a place here, `None` when it is not there or its cells are new. `added` are the
    /// values of its column `at`, of which the described ones count.
    pub fn describing_columns(
        &self,
        made: Value,
        to: impl Fn(&Table, usize) -> Option<usize>,
        added: Vec<(usize, usize, Value)>,
    ) -> Value {
        let Value::Table(out) = &made else {
            return made;
        };
        let mut cells = Items::new();
        if let (Some(items), Value::Table(t)) = (self.items(), self.plain()) {
            let width = t.columns.len().max(1);
            for (at, v) in items {
                if let Some(c) = to(out, at % width) {
                    cells.insert(cell(out, at / width, c), v.clone());
                }
            }
        }
        cells.extend(added.into_iter().map(|(row, c, v)| (cell(out, row, c), v)));
        Value::with(made, None, cells)
    }

    /// `made`, a table whose rows are those of `tables` one after the other, with the metadata of their cells: each in
    /// the column of its name.
    pub fn describing_appended(tables: &[Value], made: Value) -> Value {
        let Value::Table(out) = &made else {
            return made;
        };
        let (mut cells, mut above) = (Items::new(), 0usize);
        for v in tables {
            let Value::Table(t) = v.plain() else { continue };
            let width = t.columns.len().max(1);
            for (at, item) in v.items().into_iter().flatten() {
                if let Some(c) = t.columns.get(at % width).and_then(|c| out.index(&c.name)) {
                    cells.insert(cell(out, above.saturating_add(at / width), c), item.clone());
                }
            }
            above = above.saturating_add(t.rows.len());
        }
        Value::with(made, None, cells)
    }

    /// `made`, a table of new rows, with the values `described` of its cells (row, column).
    pub fn describing_cells(made: Value, described: Vec<(usize, usize, Value)>) -> Value {
        let Value::Table(out) = &made else {
            return made;
        };
        let cells = described
            .into_iter()
            .map(|(row, c, v)| (cell(out, row, c), v))
            .collect();
        Value::with(made, None, cells)
    }

    /// [`Value::describing_columns`] by the columns' names, which the step kept.
    pub fn describing_named(&self, made: Value) -> Value {
        let Value::Table(t) = self.plain() else {
            return made;
        };
        self.describing_columns(made, |out, c| out.index(&t.columns.get(c)?.name), Vec::new())
    }

    /// `made`, the table whose rows are the lists or records of this value, with the metadata its
    /// cells had in them.
    pub fn describing_cells_of(&self, made: Value) -> Value {
        let (Some(rows), Value::Table(t)) = (self.items(), &made) else {
            return made;
        };
        let width = t.columns.len();
        let mut cells = Items::new();
        for (row, v) in rows.iter().filter(|(row, _)| **row < t.rows.len()) {
            for (at, item) in v.items().into_iter().flatten() {
                let column = match v.plain() {
                    Value::Record(r) => r.names.get(*at).and_then(|n| t.index(n)),
                    _ => Some(*at).filter(|c| *c < width),
                };
                if let Some(c) = column {
                    cells.insert(cell(t, *row, c), item.clone());
                }
            }
        }
        Value::with(made, None, cells)
    }
}

/// How deep the expressions of a row function are looked at for metadata.
const LOOKED: usize = 100;
/// Most expressions looked at: a function may call others twice each, and itself.
const MOST_LOOKED: usize = 10_000;

/// Whether what the function `f` gives may have metadata, its argument having none: it writes some
/// (`meta`), or passes along a value that has. Asked of the steps that call `f` on every row, whose
/// faster ways give plain values. It reads the expression alone, and the names evaluated so far: one that
/// is not has not been read.
pub(crate) fn may_describe(interp: &Interp, f: &Value) -> bool {
    let Value::Function(f) = f.plain() else {
        return true;
    };
    match &**f {
        Func::Closure { params, body, env } => {
            let mut bound = params.iter().map(|p| (Rc::clone(&p.name), false)).collect();
            Look {
                interp,
                left: MOST_LOOKED,
            }
            .passes(body, env, &mut bound, LOOKED)
        }
        Func::Builtin(b) => b.meta == Meta::Whole,
        _ => false,
    }
}

struct Look<'a> {
    interp: &'a Interp,
    /// How many more expressions it looks at.
    left: usize,
}

impl Look<'_> {
    /// [`may_describe`] of the expression `e`; `bound`: the names bound inside the function, the innermost
    /// last, and whether their value may have metadata.
    fn passes(&mut self, e: &Expr, env: &Env, bound: &mut Vec<(Rc<str>, bool)>, deep: usize) -> bool {
        let (Some(deep), Some(left)) = (deep.checked_sub(1), self.left.checked_sub(1)) else {
            return true;
        };
        self.left = left;
        match e {
            Expr::Meta(..) => true,
            Expr::Ident(n) | Expr::Inclusive(n) => match bound.iter().rev().find(|(b, _)| b == n) {
                Some((_, passes)) => *passes,
                None => self.interp.is_described(env, n),
            },
            Expr::HidesOwnName(x) | Expr::Field(x, ..) | Expr::Project(x, ..) | Expr::Item(x, ..) => {
                self.passes(x, env, bound, deep)
            }
            Expr::Let(bindings, body) => {
                let outer = bound.len();
                bound.extend(bindings.iter().map(|(n, _)| (Rc::clone(n), false)));
                if bindings.iter().any(|(_, x)| self.passes(x, env, bound, deep)) {
                    bound.iter_mut().skip(outer).for_each(|b| b.1 = true);
                }
                let r = self.passes(body, env, bound, deep);
                bound.truncate(outer);
                r
            }
            Expr::If(_, a, b) | Expr::Binary(BinOp::Concat, a, b) => {
                self.passes(a, env, bound, deep) || self.passes(b, env, bound, deep)
            }
            // a function given to another (`List.Transform(l, each k)`)
            Expr::Func(params, body) => {
                let outer = bound.len();
                bound.extend(params.iter().map(|p| (Rc::clone(&p.name), false)));
                let r = self.passes(body, env, bound, deep);
                bound.truncate(outer);
                r
            }
            Expr::Call(f, args) => {
                let given = args.iter().any(|a| self.passes(a, env, bound, deep));
                let named = match &**f {
                    Expr::Ident(n) if !bound.iter().any(|(b, _)| b == n) => self.interp.known(env, n),
                    _ => return true,
                };
                match named {
                    Some(Value::Function(g)) => match &*g {
                        Func::Builtin(b) => match b.meta {
                            Meta::Dropped | Meta::Given => false,
                            Meta::Whole => true,
                            _ => given,
                        },
                        Func::Closure { params, body, env } => {
                            let mut inner = params.iter().map(|p| (Rc::clone(&p.name), given)).collect();
                            self.passes(body, env, &mut inner, deep)
                        }
                        _ => given,
                    },
                    Some(_) => true,
                    // not read so far
                    None => false,
                }
            }
            Expr::List(items) => items.iter().any(|i| match i {
                ListItem::One(x) => self.passes(x, env, bound, deep),
                ListItem::Range(..) => false,
            }),
            Expr::Record(fields) => fields.iter().any(|(_, x)| self.passes(x, env, bound, deep)),
            Expr::Try(x, handler) => {
                self.passes(x, env, bound, deep)
                    || match handler {
                        Handler::None => false,
                        Handler::Otherwise(o) => self.passes(o, env, bound, deep),
                        Handler::Catch(_, body) => self.passes(body, env, bound, deep),
                    }
            }
            Expr::Const(_)
            | Expr::Unary(..)
            | Expr::Binary(..)
            | Expr::Is(..)
            | Expr::As(..)
            | Expr::Type(_)
            | Expr::Error(_)
            | Expr::NotImplemented
            | Expr::StepCycle => false,
        }
    }
}

/// The position of a cell among a table's [`Items`].
pub(crate) fn cell(t: &Table, row: usize, column: usize) -> usize {
    row.saturating_mul(t.columns.len()).saturating_add(column)
}
