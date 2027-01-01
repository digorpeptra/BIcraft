//! The data files of a Delta Lake table that no row a filter keeps is in, found from what the log says of each: its
//! partition values and the statistics of its columns (`docs/formats/data-sources.md`, *Delta Lake tables*).
//!
//! Role: filter table
//!
//! A file is left out when the condition can be true for none of its rows and raises an error for none: the filter
//! still runs on the rows of the others, so what is not understood here only costs time. The part of a condition that reads
//! partition columns alone is evaluated with the values the log gives; a column compared with a value that no row changes
//! is compared with the least and the greatest one of the file. Statistics may be wider than the file's values, never narrower
//! (Delta Transaction Log Protocol, *Per-file Statistics*), but for texts, cut at a length the log does not say: these are not
//! used.

use std::collections::HashMap;
use std::rc::Rc;

use super::delta::Opened;
use super::delta_log::{DataFile, DeltaColumn, DeltaType};
use super::delta_rows::{given, partition_value};
use super::table::{of_names, truthy};
use crate::m::ast::{BinOp, Expr};
use crate::m::eval::{Interp, TICKS_PER_DAY, TICKS_PER_MS, blocks};
use crate::m::json;
use crate::m::value::{Flow, Func, Record, Res, Table, Value};

/// A filter over the table's rows: its function, and the names of the columns that are still the table's own there.
pub(crate) type Condition = (Value, Vec<Rc<str>>);

/// What is known of a condition over a file's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    /// True for none, an error for none.
    Never,
    /// An error for none.
    Sound,
    Unknown,
}

/// The least and the greatest value of a column of a file, as numbers a little apart from them, and its nulls.
#[derive(Debug, Clone, Copy, Default)]
struct Spread {
    range: Option<(f64, f64)>,
    /// Whether every row is null, and whether none is.
    all_null: bool,
    no_null: bool,
}

/// The files that may have rows every one of `conditions`, the last one evaluated first, is true for, in their order; `None`: all may.
pub(crate) fn kept(interp: &mut Interp, of: &Opened, conditions: &[Condition]) -> Res<Option<Vec<usize>>> {
    let mut tests = Vec::with_capacity(conditions.len());
    for (f, names) in conditions.iter().rev() {
        let Value::Function(func) = f else { break };
        let Func::Closure { params, body, .. } = &**func else {
            break;
        };
        let [param] = params.as_slice() else { break };
        let test = Test {
            f: func,
            param: &param.name,
            columns: &of.table.columns,
            shape: of_names(names),
            constants: HashMap::new(),
        };
        tests.push((test, body));
    }
    let mut out = Vec::new();
    for (at, file) in of.table.files.iter().enumerate() {
        interp.tick(1)?;
        let mut stats = None;
        let mut told = Told::Sound;
        for (test, body) in &mut tests {
            told = test.told(interp, body, file, &mut stats)?;
            if told != Told::Sound {
                break;
            }
        }
        if told != Told::Never {
            out.push(at);
        }
    }
    Ok((out.len() < of.table.files.len()).then_some(out))
}

struct Test<'a> {
    f: &'a Rc<Func>,
    param: &'a str,
    columns: &'a [DeltaColumn],
    /// The columns that are the table's.
    shape: Table,
    /// The values no row changes, by their expressions.
    constants: HashMap<*const Expr, Option<Value>>,
}

/// A file's statistics, once they are read; `Some(None)`: it has none.
type Stats = Option<Option<Rc<Record>>>;

impl<'a> Test<'a> {
    /// What the condition `e` gives the rows of `file`.
    fn told(&mut self, interp: &mut Interp, e: &Expr, file: &DataFile, stats: &mut Stats) -> Res<Told> {
        if let Some(told) = self.known(interp, e, file)? {
            return Ok(told);
        }
        Ok(match e {
            Expr::Binary(BinOp::And, a, b) => match self.told(interp, a, file, stats)? {
                // the second one is not evaluated
                Told::Never => Told::Never,
                Told::Sound => self.told(interp, b, file, stats)?,
                Told::Unknown => Told::Unknown,
            },
            Expr::Binary(BinOp::Or, a, b) => {
                let a = self.told(interp, a, file, stats)?;
                if a == Told::Unknown {
                    return Ok(a);
                }
                match self.told(interp, b, file, stats)? {
                    Told::Never => a,
                    told => told,
                }
            }
            Expr::Binary(op, a, b) => {
                let (column, value, op) = match (self.column(a), self.column(b)) {
                    (Some(c), None) => (c, &**b, *op),
                    (None, Some(c)) => (c, &**a, turned(*op)),
                    _ => return Ok(Told::Unknown),
                };
                let Some(value) = self.constant(interp, value)? else {
                    return Ok(Told::Unknown);
                };
                compared(interp, column, op, &value, file, stats)
            }
            _ => Told::Unknown,
        })
    }

    /// The column of the table that `e` reads of a row, one of the files'.
    fn column(&self, e: &Expr) -> Option<&'a DeltaColumn> {
        let Expr::Field(of, name, _) = e else { return None };
        if !matches!(&**of, Expr::Ident(p) if **p == *self.param) {
            return None;
        }
        self.shape.index(name)?;
        self.columns.iter().find(|c| c.name == *name && !c.partition)
    }

    /// What `e` gives when it reads no column but those of the partition; `None`: it reads others.
    fn known(&self, interp: &mut Interp, e: &Expr, file: &DataFile) -> Res<Option<Told>> {
        let mut used = vec![false; self.shape.columns.len()];
        if !blocks::fields_of(e, self.param, &self.shape, &mut used) {
            return Ok(None);
        }
        let mut row = Vec::new();
        for (c, _) in self.shape.columns.iter().zip(&used).filter(|(_, used)| **used) {
            let column = self.columns.iter().find(|d| d.name == c.name && d.partition);
            let Some(column) = column else { return Ok(None) };
            // (one the log gives badly is an error once the file is read)
            match given(column, file) {
                Ok(v) => row.push((Rc::clone(&c.name), v)),
                Err(Flow::Err(_)) => return Ok(Some(Told::Unknown)),
                Err(e) => return Err(e),
            }
        }
        let row = Value::Record(Rc::new(Record::new(row)));
        Ok(Some(match self.evaluated(interp, e, row)? {
            Some(v) => match truthy(Ok(v)) {
                Ok(true) => Told::Sound,
                Ok(false) => Told::Never,
                Err(_) => Told::Unknown,
            },
            None => Told::Unknown,
        }))
    }

    /// The value of `e`, which reads nothing of a row; `None` when it does, or raises.
    fn constant(&mut self, interp: &mut Interp, e: &Expr) -> Res<Option<Value>> {
        let at: *const Expr = e;
        if let Some(v) = self.constants.get(&at) {
            return Ok(v.clone());
        }
        let mut used = vec![false; self.shape.columns.len()];
        let v = if blocks::fields_of(e, self.param, &self.shape, &mut used) && !used.contains(&true) {
            self.evaluated(interp, e, Value::Null)?
        } else {
            None
        };
        self.constants.insert(at, v.clone());
        Ok(v)
    }

    /// `e`, a part of the function, for the row `row`; `None`: it raises.
    fn evaluated(&self, interp: &mut Interp, e: &Expr, row: Value) -> Res<Option<Value>> {
        let Func::Closure { params, env, .. } = &**self.f else {
            return Ok(None);
        };
        let part = Func::Closure {
            params: Rc::clone(params),
            body: Rc::new(e.clone()),
            env: env.clone(),
        };
        match interp.call(&Value::Function(Rc::new(part)), vec![row]) {
            Ok(v) => Ok(Some(v.plain().clone())),
            Err(Flow::Err(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// The comparison with its two sides exchanged.
fn turned(op: BinOp) -> BinOp {
    match op {
        BinOp::Lt => BinOp::Gt,
        BinOp::Le => BinOp::Ge,
        BinOp::Gt => BinOp::Lt,
        BinOp::Ge => BinOp::Le,
        op => op,
    }
}

/// A value as a number in the order of its type; `None` for a type whose statistics are not used.
fn number(v: &Value, ty: &DeltaType) -> Option<f64> {
    match (v, ty) {
        (Value::Number(n), DeltaType::Int(_) | DeltaType::Float | DeltaType::Double | DeltaType::Decimal) => {
            Some(n.f()).filter(|x| x.is_finite())
        }
        (Value::Date(day), DeltaType::Date) => Some(day.checked_mul(TICKS_PER_DAY)? as f64),
        (Value::DateTime(t), DeltaType::TimestampNtz) => Some(*t as f64),
        (Value::DateTimeZone(t, minutes), DeltaType::Timestamp) => {
            let offset = i64::from(*minutes).checked_mul(60_000 * TICKS_PER_MS)?;
            Some(t.checked_sub(offset)? as f64)
        }
        _ => None,
    }
}

/// What `column op value` gives the rows of `file`.
fn compared(
    interp: &Interp,
    column: &DeltaColumn,
    op: BinOp,
    value: &Value,
    file: &DataFile,
    stats: &mut Stats,
) -> Told {
    let stats = stats.get_or_insert_with(|| {
        let read = json::parse(
            file.stats.as_ref()?,
            interp.limits.max_depth,
            interp.limits.max_rows,
        );
        match read {
            Ok(Value::Record(r)) => Some(r),
            _ => None,
        }
    });
    let spread = stats.as_ref().map(|s| spread(s, column)).unwrap_or_default();
    // (a file's values that no cell holds raise an error: a range of those that do says that there is none)
    let sound = matches!(
        column.ty,
        DeltaType::Int(_) | DeltaType::Float | DeltaType::Double | DeltaType::Decimal
    ) || spread.range.is_some()
        || spread.all_null;
    let never = match (op, value) {
        (BinOp::Eq, Value::Null) => spread.no_null,
        (BinOp::Ne, Value::Null) => spread.all_null,
        (BinOp::Eq | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge, value) => {
            let Some(x) = number(value, &column.ty) else {
                return Told::Unknown;
            };
            spread.all_null
                || spread.range.is_some_and(|(least, greatest)| match op {
                    BinOp::Eq => x < least || x > greatest,
                    BinOp::Lt => x <= least,
                    BinOp::Le => x < least,
                    BinOp::Gt => x >= greatest,
                    _ => x > greatest,
                })
        }
        _ => return Told::Unknown,
    };
    match (sound, never) {
        (false, _) => Told::Unknown,
        (true, true) => Told::Never,
        (true, false) => Told::Sound,
    }
}

fn spread(stats: &Record, column: &DeltaColumn) -> Spread {
    let of = |what: &str| match stats.get(what) {
        Some(Value::Record(r)) => r.get(&column.physical).cloned(),
        _ => None,
    };
    let bound = |what: &str| {
        let v = match (of(what)?, &column.ty) {
            (Value::Text(t), DeltaType::Date | DeltaType::Timestamp | DeltaType::TimestampNtz) => {
                partition_value(&t, &column.ty).ok().flatten()?
            }
            (v, _) => v,
        };
        number(&v, &column.ty)
    };
    // (numbers of more digits than a double holds, and moments cut at the millisecond)
    let whole = matches!(column.ty, DeltaType::Int(_));
    let slack = |x: f64| {
        if whole && x.abs() < 1e15 {
            0.0
        } else {
            x.abs() * 1e-14
        }
    };
    let after = match column.ty {
        DeltaType::Timestamp | DeltaType::TimestampNtz => TICKS_PER_MS as f64,
        _ => 0.0,
    };
    let range = bound("minValues").zip(bound("maxValues"));
    let nulls = of("nullCount").and_then(|v| match v {
        Value::Number(n) => Some(n.f()),
        _ => None,
    });
    let rows = match stats.get("numRecords") {
        Some(Value::Number(n)) => Some(n.f()),
        _ => None,
    };
    Spread {
        range: range.map(|(a, b)| (a - slack(a), b + slack(b) + after)),
        all_null: nulls.zip(rows).is_some_and(|(nulls, rows)| nulls == rows),
        no_null: nulls == Some(0.0),
    }
}
