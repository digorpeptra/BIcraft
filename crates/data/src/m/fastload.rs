//! What the fast paths of plain loads share (`fastparquet`, `fastexcel`, `fastjson`): the
//! query's last `Table.TransformColumnTypes` step, the columns chosen around it, the conversion of one M value as that step
//! and the load make it, and the loaded columns as a table.
//!
//! Role: load table (fast-path)

use super::ast::Expr;
use super::convert::{self, CultureInfo};
use super::eval::Interp;
use super::fastcsv::Steps;
use super::value::{Facet, Flow, Kind, MType, Value};
use crate::value::{self as cv, Coercion};
use crate::{CellValue, Chunk, ChunkColumn, ColumnData, DataType, DateKind, Error, TableData, Values};

/// A query's columns: their names, and their types in M.
pub(super) type Columns = Vec<(String, Kind, Facet)>;

/// The type step: each column's new type, and the culture of the conversions.
pub(super) struct Types {
    pub(super) ops: Vec<(String, MType)>,
    pub(super) culture: CultureInfo,
}

impl Types {
    /// The columns a type step names, with their types.
    pub(super) fn ops(t: Option<&Self>) -> &[(String, MType)] {
        t.map_or(&[], |t| &t.ops)
    }

    /// The type step's type for column `name`.
    pub(super) fn of(t: Option<&Self>, name: &str) -> Option<MType> {
        t.and_then(|t| t.ops.iter().find(|(n, _)| *n == name).map(|(_, ty)| ty.clone()))
    }
}

/// `top` read as `Table.TransformColumnTypes(<input>, {{name, type}, …}[, culture])` (types
/// the fast paths take, no column named twice): the step and its input; or no step and `top`.
/// `None` when the step's arguments do not read so (the evaluator runs the query).
pub(super) fn types_step<'e>(
    steps: &Steps<'e>,
    interp: &mut Interp,
    top: &'e Expr,
) -> Option<(Option<Types>, &'e Expr)> {
    let Some(ta) = steps.call(interp, top, "Table.TransformColumnTypes") else {
        return Some((None, top));
    };
    let list = steps.value(interp, ta.get(1))?;
    let c = steps.value(interp, ta.get(2))?;
    let culture = super::lib::culture_arg(interp, &c).ok()?;
    let mut ops: Vec<(String, MType)> = Vec::new();
    for p in super::lib::table::pairs(&list).ok()? {
        let name = super::lib::text(p.first().unwrap_or(&Value::Null))
            .ok()?
            .to_string();
        let ty = super::lib::mtype(p.get(1).unwrap_or(&Value::Null)).ok()?;
        if !super::fastcsv::supported(&ty) || ops.iter().any(|(n, _)| *n == name) {
            return None;
        }
        ops.push((name, ty));
    }
    Some((Some(Types { ops, culture }), steps.resolve(ta.first()?)))
}

/// `Table.SelectColumns(…, names)`, or `Table.RemoveColumns` (`false`), as written.
pub(super) type Choice = (bool, Vec<String>);

/// The steps that choose columns `top` starts with, the last one first, and what they choose from;
/// `None` when one is not a plain list of names.
pub(super) fn choices<'e>(
    steps: &Steps<'e>,
    interp: &mut Interp,
    top: &'e Expr,
) -> Option<(Vec<Choice>, &'e Expr)> {
    let mut found = Vec::new();
    let mut top = top;
    loop {
        let (keep, args) = if let Some(a) = steps.call(interp, top, "Table.SelectColumns") {
            (true, a)
        } else if let Some(a) = steps.call(interp, top, "Table.RemoveColumns") {
            (false, a)
        } else {
            return Some((found, top));
        };
        let [input, names] = args else { return None };
        let names = match steps.value(interp, Some(names))? {
            Value::Text(t) => vec![t.to_string()],
            Value::List(l) => l
                .iter()
                .map(|v| match v {
                    Value::Text(t) => Some(t.to_string()),
                    _ => None,
                })
                .collect::<Option<_>>()?,
            _ => return None,
        };
        found.push((keep, names));
        top = steps.resolve(input);
    }
}

/// `columns`, each of the name `named` gives, as the steps leave them; `None` when one names a column
/// twice or one that is not there, or leaves none (the evaluator reports it).
fn choose<T>(mut columns: Vec<T>, steps: &[Choice], named: impl Fn(&T) -> &str) -> Option<Vec<T>> {
    for (keep, names) in steps.iter().rev() {
        let mut taken = Vec::with_capacity(names.len());
        for n in names {
            let at = columns.iter().position(|c| named(c) == n)?;
            taken.push(columns.remove(at));
        }
        if *keep {
            columns = taken;
        }
    }
    // (a table without columns is the evaluator's)
    (!columns.is_empty() || steps.is_empty()).then_some(columns)
}

/// The columns a query keeps, chosen before and after its type step.
#[derive(Default)]
pub(super) struct Chosen {
    pub(super) first: Vec<Choice>,
    pub(super) last: Vec<Choice>,
}

impl Chosen {
    /// Whether every column is kept, in its place.
    pub(super) fn is_all(&self) -> bool {
        self.first.is_empty() && self.last.is_empty()
    }

    /// Those of `columns`, each of the name `named` gives, that are kept, in their order; `None` when a
    /// step names one that is not there, the evaluator's to report.
    pub(super) fn of<T>(
        &self,
        columns: Vec<T>,
        types: &[(String, MType)],
        named: impl Fn(&T) -> &str,
    ) -> Option<Vec<T>> {
        let columns = choose(columns, &self.first, &named)?;
        let there = |name: &str| columns.iter().any(|c| named(c) == name);
        if types.iter().any(|(n, _)| !there(n)) {
            return None;
        }
        choose(columns, &self.last, named)
    }
}

/// `top` read as a type step ([`types_step`]) before and after which columns may be chosen: what is
/// kept, the types, and the table they come from.
pub(super) fn chosen_step<'e>(
    steps: &Steps<'e>,
    interp: &mut Interp,
    top: &'e Expr,
) -> Option<(Chosen, Option<Types>, &'e Expr)> {
    let (last, top) = choices(steps, interp, top)?;
    let (types, table) = types_step(steps, interp, top)?;
    let (first, table) = choices(steps, interp, table)?;
    Some((Chosen { first, last }, types, table))
}

/// A type step's conversion as a worker thread carries it: an [`MType`] holds `Rc`s, so the
/// thread gets a plain type's kind and facet and builds its own.
#[derive(Clone, Copy)]
pub(super) struct Step {
    kind: Kind,
    facet: Facet,
}

impl Step {
    /// The step of a type a fast path takes and a thread can carry (`fields: None`); `None` for
    /// another type, whose column is converted on this thread.
    pub(super) fn of(t: &MType) -> Option<Self> {
        (t.fields.is_none() && t.ext.is_none()).then_some(Self {
            kind: t.kind,
            facet: t.facet,
        })
    }

    pub(super) fn mtype(self) -> MType {
        MType::facet(self.kind, self.facet)
    }
}

/// One loaded column: its name, its type in the table, and the type step's conversion.
#[derive(Clone)]
pub(super) struct Conv {
    pub(super) name: String,
    /// `None`: inferred from the values (an untyped column).
    pub(super) declared: Option<DataType>,
    /// The type step's type for this column: each value is converted to it.
    pub(super) to: Option<MType>,
    pub(super) kind: Option<DateKind>,
}

impl Conv {
    /// A column of M type `mtype` (its type in the table), converted by the type step to `to`
    /// when that names it. `None` for a type that does not load (the evaluator reports it).
    pub(super) fn new(name: String, mtype: &MType, to: Option<MType>) -> Option<Self> {
        // a step to the type the column has changes nothing
        let same = |t: &MType| {
            (t.kind, t.facet) == (mtype.kind, mtype.facet) && t.fields.is_none() && t.ext.is_none()
        };
        let to = to.filter(|t| !same(t) || t.kind == Kind::Any);
        let mtype = to.as_ref().unwrap_or(mtype);
        let declared = super::column_type(mtype).ok()?;
        let kind = mtype.date_kind();
        Some(Conv {
            name,
            declared,
            to,
            kind,
        })
    }

    /// The column's value of an M value, as the type step and the load make it; `None` when the
    /// conversion raises what the evaluator stops on or the load refuses the value (the
    /// evaluator reports it). `erred` is set when the value is an error (loaded as a blank).
    pub(super) fn load(
        &self,
        m: Value,
        culture: &CultureInfo,
        nulls: bool,
        erred: &mut bool,
    ) -> Option<CellValue> {
        let mut m = m;
        if let Some(to) = &self.to
            && !matches!(m, Value::Error(_))
        {
            m = Value::store(convert::convert_to(&m, to, culture)).ok()?;
        }
        if matches!(m, Value::Error(_)) {
            *erred = true;
        }
        let cell = super::cell(&m, self.declared, nulls).ok()?;
        self.coerce(cell)
    }

    /// A loaded cell coerced to the column's type (an untyped column's are coerced with the
    /// table, [`table`]).
    pub(super) fn coerce(&self, cell: CellValue) -> Option<CellValue> {
        match self.declared {
            Some(t) => cv::coerce(
                cell,
                t,
                Coercion {
                    parse_text: false,
                    format_text: false,
                },
            )
            .ok(),
            None => Some(cell),
        }
    }
}

/// An evaluator's flow as the fast path's outcome: a fatal error is the load's error, a value
/// error is the evaluator's to report.
pub(super) fn fail<T>(f: Flow) -> Option<Result<T, Error>> {
    match f {
        Flow::Fatal(e) => Some(Err(e)),
        Flow::Err(_) => None,
    }
}

/// The columns as a table (an untyped column's type inferred from its values, as the load
/// infers it).
pub(super) fn table(cols: &[Conv], values: Vec<Vec<CellValue>>) -> Result<TableData, Error> {
    let mut columns = Vec::with_capacity(cols.len());
    for (c, values) in cols.iter().zip(values) {
        let (data_type, values) = match c.declared {
            Some(t) => (t, values),
            None => {
                let t = cv::infer_from_values(&values);
                let mode = Coercion {
                    parse_text: false,
                    format_text: true,
                };
                let mut out = Vec::with_capacity(values.len());
                for (i, v) in values.into_iter().enumerate() {
                    out.push(cv::coerce(v, t, mode).map_err(|message| Error::Value {
                        row: i + 1,
                        column: c.name.clone(),
                        message,
                    })?);
                }
                (t, out)
            }
        };
        columns.push(ColumnData {
            name: c.name.clone(),
            data_type,
            values,
        });
    }
    let mut data = TableData::new(columns)?;
    data.set_date_kinds(cols.iter().map(|c| c.kind).collect());
    Ok(data)
}

/// [`table`] of columns some of which may be packed ([`Values`]): a packed column is of its
/// declared type; a column of cells is typed as [`table`] types it.
pub(super) fn chunk(cols: &[Conv], values: Vec<Values>) -> Result<Chunk, Error> {
    if values.iter().all(|v| matches!(v, Values::Cells(_))) {
        let cells = values.into_iter().map(Values::into_cells).collect();
        return table(cols, cells).map(Chunk::from);
    }
    let mut columns = Vec::with_capacity(cols.len());
    for (c, values) in cols.iter().zip(values) {
        let column = match (c.declared, values) {
            (Some(data_type), values) => ChunkColumn {
                name: c.name.clone(),
                data_type,
                values,
            },
            (None, values) => {
                let one = table(std::slice::from_ref(c), vec![values.into_cells()])?;
                match one.into_columns().pop() {
                    Some(col) => ChunkColumn {
                        name: col.name,
                        data_type: col.data_type,
                        values: Values::Cells(col.values),
                    },
                    None => return Err(Error::InvalidTable(format!("column `{}` was not loaded", c.name))),
                }
            }
        };
        columns.push(column);
    }
    let mut data = Chunk::new(columns)?;
    data.set_date_kinds(cols.iter().map(|c| c.kind).collect());
    Ok(data)
}
