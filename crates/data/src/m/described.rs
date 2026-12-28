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

use super::value::{Record, Table, Value};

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
    /// [`Meta::Items`] of the lists or records in its first argument.
    Nested,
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
}

/// Metadata may hold a value whose metadata holds another, as deep as an evaluation is long: what is
/// inside is taken out and dropped one value at a time, never one inside the other.
impl Drop for Described {
    fn drop(&mut self) {
        fn open(d: &mut Described, left: &mut Vec<Value>) {
            left.extend(d.meta.take());
            left.extend(std::mem::take(&mut d.items).into_values());
            left.push(std::mem::replace(&mut d.value, Value::Null));
        }
        let mut left = Vec::new();
        open(self, &mut left);
        while let Some(v) = left.pop() {
            match v {
                Value::Described(d) => {
                    if let Ok(mut d) = Rc::try_unwrap(d) {
                        open(&mut d, &mut left);
                    }
                }
                Value::List(l) => left.extend(Rc::try_unwrap(l).unwrap_or_default()),
                Value::Record(r) => {
                    if let Ok(r) = Rc::try_unwrap(r) {
                        left.extend(r.values);
                    }
                }
                _ => {}
            }
        }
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
        if meta.is_none() && items.is_empty() {
            value
        } else {
            Value::Described(Rc::new(Described { value, meta, items }))
        }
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
        let (value, items) = match self {
            Value::Described(d) => (d.value.clone(), d.items.clone()),
            v => (v, Items::new()),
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
        Value::with(value, some.then_some(meta), items)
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
                values: put(&r.values),
                view_error: r.view_error,
                ty: r.ty.clone(),
            })),
            v => v.clone(),
        }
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
                    values,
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

/// The position of a cell among a table's [`Items`].
pub(crate) fn cell(t: &Table, row: usize, column: usize) -> usize {
    row.saturating_mul(t.columns.len()).saturating_add(column)
}
