//! A column of records, or of lists of one length, held as a column for each field (G1045;
//! docs/formats/data-sources.md, *Steps by blocks*).
//!
//! Role: store table column
//!
//! `each [Net = …, Tax = …]`, `each try …` and `each {…, …}` made a record or a list as a value for each
//! row, which the next step, most often an expand, took apart. Their fields are written into columns
//! instead ([`Fields`]), and a row's value is made only when something reads it.

use std::rc::Rc;

use super::cols::{Builder, Cells, Joined, NONE};
use super::value::{Record, Value};

/// The names of a row's record, in its order; `None`: a list.
type Names = Option<Rc<Vec<Rc<str>>>>;

/// What some rows hold.
#[derive(Debug, Clone)]
struct Shape {
    names: Names,
    /// Which columns its values are in.
    at: Vec<usize>,
}

/// A column of records or lists.
#[derive(Debug)]
pub(crate) struct Fields {
    /// The name of each column (empty for a list's).
    names: Vec<Rc<str>>,
    columns: Vec<Rc<Cells>>,
    shapes: Vec<Shape>,
    /// Each row's shape; [`NONE`]: a null.
    of: Vec<u32>,
}

impl Fields {
    pub fn len(&self) -> usize {
        self.of.len()
    }

    /// The columns of a list's items, when every row is a list.
    pub fn items(&self) -> Option<&[Rc<Cells>]> {
        let one = matches!(self.shapes.as_slice(), [s] if s.names.is_none());
        (one && self.of.iter().all(|s| *s == 0)).then_some(&self.columns)
    }

    /// Whether every row is a record or a null.
    pub fn are_records(&self) -> bool {
        self.shapes.iter().all(|s| s.names.is_some())
    }

    /// The field `name` of every row: null where a record has none; `None` when none has one.
    pub fn field(&self, name: &str) -> Option<&Rc<Cells>> {
        self.columns.get(self.names.iter().position(|n| **n == *name)?)
    }

    pub fn value(&self, row: usize) -> Value {
        let shape = self.of.get(row).filter(|s| **s != NONE);
        let Some(shape) = shape.and_then(|s| self.shapes.get(*s as usize)) else {
            return Value::Null;
        };
        let columns = shape.at.iter().filter_map(|&c| self.columns.get(c));
        let values: Vec<Value> = columns.map(|c| c.value(row)).collect();
        match &shape.names {
            None => Value::list(values),
            Some(names) => Value::Record(Rc::new(Record {
                names: Rc::clone(names),
                view_error: false,
                ty: None,
                values: values.into(),
            })),
        }
    }

    /// The rows `pick` names, in its order; [`NONE`] gives a null.
    pub fn gather(&self, pick: &[u32]) -> Self {
        let of = |i: &u32| self.of.get(*i as usize).copied().unwrap_or(NONE);
        Self {
            names: self.names.clone(),
            columns: self.columns.iter().map(|c| Rc::new(c.gather(pick))).collect(),
            shapes: self.shapes.clone(),
            of: pick.iter().map(of).collect(),
        }
    }
}

/// A [`Fields`] being put together from the workers' parts, in row order.
pub(crate) struct Making {
    names: Vec<Rc<str>>,
    columns: Vec<Joined>,
    shapes: Vec<Shape>,
    of: Vec<u32>,
}

impl Making {
    /// Most rows are a record of the fields `names`, or a list of `width` items.
    pub fn new(names: Names, width: usize, rows: usize) -> Self {
        Self {
            names: match &names {
                Some(n) => n.to_vec(),
                None => vec![Rc::from(""); width],
            },
            columns: (0..width).map(|_| Joined::with_capacity(rows)).collect(),
            shapes: vec![Shape {
                names,
                at: (0..width).collect(),
            }],
            of: Vec::with_capacity(rows),
        }
    }

    /// The shape of a value the evaluator made, and its values; `None` when it is neither a null, a plain
    /// record nor a list as long as the others.
    fn shape<'v>(&mut self, v: &'v Value) -> Option<(u32, &'v [Value])> {
        let (names, values) = match v {
            Value::Record(r) if r.ty.is_none() && !r.view_error => (Some(&r.names), r.values.as_slice()),
            Value::List(l) => (None, l.as_slice()),
            Value::Null => return Some((NONE, &[])),
            _ => return None,
        };
        let known = self.shapes.iter().position(|s| match (&s.names, names) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a == b,
            (None, None) => s.at.len() == values.len(),
            _ => false,
        });
        if let Some(i) = known {
            return Some((u32::try_from(i).ok()?, values));
        }
        let names = names?;
        // a record of other fields: a column for each new one, null in the rows before
        let mut at = Vec::with_capacity(names.len());
        for n in names.iter() {
            let c = match self.names.iter().position(|m| m == n) {
                Some(c) => c,
                None => {
                    let mut nulls = Joined::with_capacity(self.of.len());
                    (0..self.of.len()).for_each(|_| nulls.push(&Value::Null));
                    self.names.push(Rc::clone(n));
                    self.columns.push(nulls);
                    self.columns.len().saturating_sub(1)
                }
            };
            at.push(c);
        }
        let names = Some(Rc::clone(names));
        self.shapes.push(Shape { names, at });
        Some((u32::try_from(self.shapes.len().checked_sub(1)?).ok()?, values))
    }

    /// Appends the rows of a worker's part, a builder for each of the first columns; those it left are
    /// `rows` of the part, whose values are `left`. `None` when one has no place here.
    pub fn append(&mut self, len: usize, part: Vec<Builder>, rows: &[usize], left: &[Value]) -> Option<()> {
        let from = self.of.len();
        // the places first: a new field's column has the rows before this part
        let mut shaped = Vec::with_capacity(left.len());
        for v in left {
            shaped.push(self.shape(v)?);
        }
        self.of.resize(from.saturating_add(len), 0);
        for (row, (shape, _)) in rows.iter().zip(&shaped) {
            *self.of.get_mut(from.saturating_add(*row))? = *shape;
        }
        let shapes = &self.shapes;
        let value = |c: usize, (shape, values): &(u32, &[Value])| {
            let i = shapes.get(*shape as usize)?.at.iter().position(|a| *a == c)?;
            values.get(i).cloned()
        };
        let mut part = part.into_iter();
        for (c, out) in self.columns.iter_mut().enumerate() {
            let mut odd = shaped.iter().map(|s| value(c, s).unwrap_or(Value::Null));
            if let Some(made) = part.next() {
                out.append(made, &mut odd);
                continue;
            }
            let mut rows = rows.iter().copied().peekable();
            for row in 0..len {
                let v = rows.next_if_eq(&row).and_then(|_| odd.next());
                out.push(&v.unwrap_or(Value::Null));
            }
        }
        Some(())
    }

    /// Appends one row the evaluator made.
    pub fn push(&mut self, v: &Value) -> Option<()> {
        self.append(1, Vec::new(), &[0], std::slice::from_ref(v))
    }

    pub fn finish(self) -> Fields {
        Fields {
            names: self.names,
            columns: self.columns.into_iter().map(|c| Rc::new(c.finish())).collect(),
            shapes: self.shapes,
            of: self.of,
        }
    }
}
