//! Equation and comparison criteria: the optional last arguments of `List.Distinct`,
//! `List.Contains`, `List.Max`, `Table.PositionOf`… that say how two values are matched or ordered.
//!
//! Role: compare row value
//!
//! The reference pages of `List.Distinct`, `List.PositionOf` and `List.PositionOfAny` list the
//! forms of an equation criterion: a key selector, a comparer, or a list of both; the other
//! `List.*` pages only name the argument, and take the same forms here
//! (`docs/formats/data-sources.md`, *Library*).

use std::cmp::Ordering;
use std::rc::Rc;

use super::list::{eq_ci, ignore_case};
use super::{conv_err, func};
use crate::m::eval::{Interp, compare_values};
use crate::m::value::{Func, Native, Record, Res, Table, Value, expr_err, missing_field};

/// Whether a function given as a criterion takes one value (a key selector) rather than two (a
/// comparer). A library function with optional parameters (`Text.Lower`) is a key selector.
pub(crate) fn selects_key(f: &Value) -> bool {
    match f {
        Value::Function(g) => match &**g {
            Func::Builtin(b) => b.min <= 1,
            _ => Interp::arity(f) <= 1,
        },
        _ => false,
    }
}

/// How two values are matched.
#[derive(Debug, Default)]
pub(crate) struct Equation {
    /// Applied to both values first.
    key: Option<Value>,
    /// Texts match whatever their case (the case-insensitive comparers).
    ignore_case: bool,
    /// Decides with the two keys; without it, they are equal or not.
    comparer: Option<Value>,
}

impl Equation {
    /// Null, a key selector, a comparer, or a list of a key selector and a comparer.
    pub(crate) fn parse(v: &Value) -> Res<Self> {
        let mut out = Self::default();
        match v {
            Value::Null => {}
            Value::List(l) => match l.as_slice() {
                [key] => out.set_key(key)?,
                [key, comparer] => {
                    out.set_key(key)?;
                    out.set_comparer(comparer)?;
                }
                _ => {
                    return expr_err(
                        "An equation criterion must be a list of a key selector and a comparer.",
                    );
                }
            },
            f if selects_key(f) => out.set_key(f)?,
            f => out.set_comparer(f)?,
        }
        Ok(out)
    }

    /// A comparer alone.
    pub(crate) fn comparer(v: &Value) -> Res<Self> {
        let mut out = Self::default();
        out.set_comparer(v)?;
        Ok(out)
    }

    fn set_key(&mut self, v: &Value) -> Res<()> {
        if !v.is_null() {
            self.key = Some(func(v)?.clone());
        }
        Ok(())
    }

    fn set_comparer(&mut self, v: &Value) -> Res<()> {
        match v {
            Value::Null => {}
            Value::Function(f) if matches!(&**f, Func::Native(Native::Comparer { .. })) => {
                self.ignore_case = ignore_case(v);
            }
            other => self.comparer = Some(func(other)?.clone()),
        }
        Ok(())
    }

    /// Whether two keys match when they are equal, so that keys can be hashed.
    pub(crate) fn by_equality(&self) -> bool {
        self.comparer.is_none()
    }

    pub(crate) fn ignores_case(&self) -> bool {
        self.ignore_case
    }

    /// The value compared for `x`, without its metadata.
    pub(crate) fn key(&self, interp: &mut Interp, x: &Value) -> Res<Value> {
        match &self.key {
            Some(f) => interp.call(f, vec![x.clone()]),
            None => Ok(x.plain().clone()),
        }
    }

    pub(crate) fn keys(&self, interp: &mut Interp, xs: &[Value]) -> Res<Vec<Value>> {
        xs.iter().map(|x| self.key(interp, x)).collect()
    }

    /// Whether two keys match. A comparer answers true or 0 when they do.
    pub(crate) fn same(&self, interp: &mut Interp, a: &Value, b: &Value) -> Res<bool> {
        let Some(f) = &self.comparer else {
            return Ok(eq_ci(a, b, self.ignore_case));
        };
        interp.tick(1)?;
        match interp.call(f, vec![a.clone(), b.clone()])? {
            Value::Logical(b) => Ok(b),
            Value::Number(n) => Ok(n.f() == 0.0),
            other => conv_err(&other, "Logical"),
        }
    }

    /// The first of `keys` that matches `k`.
    pub(crate) fn find(&self, interp: &mut Interp, keys: &[Value], k: &Value) -> Res<Option<usize>> {
        for (i, x) in keys.iter().enumerate() {
            if self.same(interp, x, k)? {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }
}

/// How two values are ordered: null, an `Order`, a key selector, a comparer, or a list of one of
/// these functions and an `Order`.
#[derive(Debug, Default)]
pub(crate) struct Comparison {
    key: Option<Value>,
    comparer: Option<Value>,
    descending: bool,
}

impl Comparison {
    pub(crate) fn parse(v: &Value) -> Res<Self> {
        let mut out = Self::default();
        match v {
            Value::Null => {}
            Value::Number(n) => out.descending = n.f() == 1.0,
            Value::List(l) => {
                if let Some(f) = l.first() {
                    out.set_function(f)?;
                }
                out.descending = matches!(l.get(1), Some(Value::Number(n)) if n.f() == 1.0);
            }
            f => out.set_function(f)?,
        }
        Ok(out)
    }

    fn set_function(&mut self, f: &Value) -> Res<()> {
        let f = func(f)?.clone();
        if selects_key(&f) {
            self.key = Some(f);
        } else {
            self.comparer = Some(f);
        }
        Ok(())
    }

    /// The value compared for `x`, without its metadata.
    pub(crate) fn key(&self, interp: &mut Interp, x: &Value) -> Res<Value> {
        match &self.key {
            Some(f) => interp.call(f, vec![x.clone()]),
            None => Ok(x.plain().clone()),
        }
    }

    /// The order of two keys.
    pub(crate) fn compare(&self, interp: &mut Interp, a: &Value, b: &Value) -> Res<Ordering> {
        let order = match &self.comparer {
            None => compare_values(a, b, false),
            Some(f) => match interp.call(f, vec![a.clone(), b.clone()])? {
                Value::Number(n) => n.f().partial_cmp(&0.0).unwrap_or(Ordering::Equal),
                other => return conv_err(&other, "Number"),
            },
        };
        Ok(if self.descending { order.reverse() } else { order })
    }
}

/// How two rows are matched: by all their columns, by some of them, or as records.
#[derive(Debug)]
pub(crate) enum RowEquation {
    /// Every column, compared one by one.
    All(Equation),
    /// These columns, each with its own comparer.
    Columns(Vec<(Rc<str>, Equation)>),
    /// The rows as records, given to a key selector or a comparer.
    Records(Equation),
}

impl RowEquation {
    /// Null, a column name, a list of columns (each a name or `{name, comparer}`, a comparer in the
    /// list applying to the columns named without one), a key selector, a comparer, or a list of a
    /// key selector and a comparer.
    pub(crate) fn parse(v: &Value) -> Res<Self> {
        let l = match v {
            Value::Null => return Ok(Self::All(Equation::default())),
            Value::Text(n) => return Ok(Self::Columns(vec![(n.clone(), Equation::default())])),
            Value::List(l) => l,
            f => {
                let by = Equation::parse(f)?;
                return Ok(match &by {
                    Equation {
                        key: None,
                        comparer: None,
                        ..
                    } => Self::All(by),
                    _ => Self::Records(by),
                });
            }
        };
        if matches!(l.first(), Some(f @ Value::Function(_)) if selects_key(f)) {
            return Ok(Self::Records(Equation::parse(v)?));
        }
        let mut columns: Vec<(Rc<str>, Option<Value>)> = Vec::new();
        let mut shared = Value::Null;
        for x in l.iter() {
            match x {
                Value::Text(n) => columns.push((n.clone(), None)),
                Value::Function(_) => shared = x.clone(),
                Value::List(inner) => {
                    let start = columns.len();
                    for y in inner.iter() {
                        match y {
                            Value::Text(n) => columns.push((n.clone(), None)),
                            Value::Function(_) => {
                                for c in columns.iter_mut().skip(start) {
                                    c.1 = Some(y.clone());
                                }
                            }
                            other => return conv_err(other, "Text"),
                        }
                    }
                }
                other => return conv_err(other, "Text"),
            }
        }
        if columns.is_empty() {
            return Self::parse(&shared);
        }
        let columns = columns
            .into_iter()
            .map(|(n, own)| Ok((n, Equation::comparer(own.as_ref().unwrap_or(&shared))?)))
            .collect::<Res<_>>()?;
        Ok(Self::Columns(columns))
    }

    /// The columns and whether their texts match in any case, when that is all there is to it.
    pub(crate) fn plain(&self) -> Option<(Option<Vec<Rc<str>>>, bool)> {
        match self {
            Self::All(by) if by.by_equality() => Some((None, by.ignore_case)),
            Self::Columns(cols) => {
                let ci = cols.first().is_some_and(|(_, by)| by.ignore_case);
                cols.iter()
                    .all(|(_, by)| by.by_equality() && by.ignore_case == ci)
                    .then(|| (Some(cols.iter().map(|(n, _)| n.clone()).collect()), ci))
            }
            _ => None,
        }
    }

    /// For each row of `t`, the first row it matches (itself when no earlier one does).
    pub(crate) fn first_matches(&self, interp: &mut Interp, t: &Table) -> Res<Vec<usize>> {
        let of_row: Vec<(Option<usize>, &Equation)> = match self {
            Self::All(by) => (0..t.columns.len()).map(|c| (Some(c), by)).collect(),
            Self::Columns(cols) => cols
                .iter()
                .map(|(n, by)| Ok((Some(super::table::index_of(t, n)?), by)))
                .collect::<Res<_>>()?,
            Self::Records(by) => vec![(None, by)],
        };
        let mut firsts: Vec<(usize, Vec<Value>)> = Vec::new();
        let mut out = Vec::with_capacity(t.rows.len());
        for (r, row) in t.rows.iter().enumerate() {
            interp.tick(1)?;
            let mut keys = Vec::with_capacity(of_row.len());
            for (c, by) in &of_row {
                let v = match c {
                    Some(c) => row.get(*c).cloned().unwrap_or(Value::Null).check()?,
                    None => crate::m::eval::row_record(t, row),
                };
                keys.push(by.key(interp, &v)?);
            }
            let mut hit = None;
            'rows: for (first, theirs) in &firsts {
                interp.tick(1)?;
                for ((_, by), (a, b)) in of_row.iter().zip(theirs.iter().zip(&keys)) {
                    if !by.same(interp, a, b)? {
                        continue 'rows;
                    }
                }
                hit = Some(*first);
                break;
            }
            out.push(hit.unwrap_or(r));
            if hit.is_none() {
                firsts.push((r, keys));
            }
        }
        Ok(out)
    }

    /// Whether `row` of `t` matches the record `rec`. By all the columns, the record must have as
    /// many fields as the table has columns when `exact`, else the row need only agree on the
    /// record's fields.
    pub(crate) fn row_is(
        &self,
        interp: &mut Interp,
        t: &Table,
        row: &[Value],
        rec: &Rc<Record>,
        exact: bool,
    ) -> Res<bool> {
        let missing = |n: &str| missing_field(n, &Value::Record(rec.clone()));
        match self {
            Self::Columns(cols) => {
                for (n, by) in cols {
                    let Some(want) = rec.get(n) else {
                        return missing(n);
                    };
                    // the row is compared as a record: a missing column is a missing field
                    let Some(c) = t.index(n) else {
                        return missing(n);
                    };
                    if !by.same(interp, row.get(c).unwrap_or(&Value::Null), want)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Self::Records(by) => {
                let ours = by.key(interp, &crate::m::eval::row_record(t, row))?;
                let theirs = by.key(interp, &Value::Record(rec.clone()))?;
                by.same(interp, &ours, &theirs)
            }
            Self::All(by) => {
                if exact && rec.names.len() != t.columns.len() {
                    return Ok(false);
                }
                for (n, want) in rec.names.iter().zip(rec.values.iter()) {
                    let Some(c) = t.index(n) else {
                        return Ok(false);
                    };
                    if !by.same(interp, row.get(c).unwrap_or(&Value::Null), want)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
        }
    }
}
