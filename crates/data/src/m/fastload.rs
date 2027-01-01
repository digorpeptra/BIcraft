//! What the fast paths of plain loads share (`fastparquet`, `fastexcel`, `fastjson`): the
//! query's last `Table.TransformColumnTypes` step, the steps that choose, order, rename and type columns ([`Shaping`]), the conversion of one M value as that step
//! and the load make it, and the loaded columns as a table.
//!
//! Role: load table (fast-path)

use std::collections::{HashMap, HashSet};

use super::ast::Expr;
use super::convert::{self, CultureInfo};
use super::eval::Interp;
use super::fastcsv::Steps;
use super::value::{Facet, Flow, Kind, MType, Value};
use crate::stamp::Losing;
use crate::value::{self as cv, Coercion};
use crate::{
    CellValue, Chunk, ChunkColumn, ColumnData, DataType, DateKind, Error, SourceOptions, TableData, Values,
};

/// A query's columns: their names, and their types in M.
pub(super) type Columns = Vec<(String, Kind, Facet)>;

/// The type step: each column's new type, and the culture of the conversions.
pub(super) struct Types {
    pub(super) ops: Vec<(String, MType)>,
    pub(super) culture: CultureInfo,
}

impl Types {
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

/// A step that only chooses, orders, renames or types columns, as written: no row of the file is read
/// for it.
enum Shape {
    /// `Table.SelectColumns`.
    Keep(Vec<String>),
    /// `Table.RemoveColumns`.
    Drop(Vec<String>),
    /// `Table.ReorderColumns`: the columns named take the places they have, in this order.
    Order(Vec<String>),
    /// `Table.RenameColumns`: each column's name, then its new one.
    Rename(Vec<(String, String)>),
    /// `Table.TransformColumnTypes`.
    Types(Vec<(String, MType)>),
}

/// The most such steps read, one after the other.
const MAX_SHAPES: usize = 256;

/// The steps between a file's columns and those a query gives ([`Shape`]), the first one first.
#[derive(Default)]
pub(super) struct Shaping {
    steps: Vec<Shape>,
    /// That of the type steps' conversions, one for all of them.
    culture: Option<CultureInfo>,
}

/// A column a query keeps.
#[derive(Debug, Clone)]
pub(super) struct Shaped<T> {
    pub(super) column: T,
    /// Its name once every step is made.
    pub(super) name: String,
    /// The type a step gives it.
    pub(super) to: Option<MType>,
}

impl Shaping {
    /// The steps `top` starts with, and the table they are made of; `None` when the arguments of one do not
    /// read so (the evaluator runs the query).
    pub(super) fn of_steps<'e>(
        steps: &Steps<'e>,
        interp: &mut Interp,
        top: &'e Expr,
    ) -> Option<(Shaping, &'e Expr)> {
        let mut found = Shaping::default();
        let mut top = top;
        while found.steps.len() < MAX_SHAPES {
            let Some((step, culture, input)) = shape(steps, interp, top)? else {
                found.steps.reverse();
                return Some((found, top));
            };
            if let Some(culture) = culture {
                // (texts converted by two languages: the evaluator's)
                if found.culture.as_ref().is_some_and(|c| c.name != culture.name) {
                    return None;
                }
                found.culture = Some(culture);
            }
            found.steps.push(step);
            top = input;
        }
        None
    }

    /// The language of the type steps, or `other` without one.
    pub(super) fn culture_or(&self, other: &CultureInfo) -> CultureInfo {
        self.culture.as_ref().unwrap_or(other).clone()
    }

    /// The language of the type steps of both, or `other` without one; `None`: they have two.
    pub(super) fn culture_with(&self, last: &Shaping, other: &CultureInfo) -> Option<CultureInfo> {
        match (&self.culture, &last.culture) {
            (Some(a), Some(b)) if a.name != b.name => None,
            (a, b) => Some(a.as_ref().or(b.as_ref()).unwrap_or(other).clone()),
        }
    }

    /// The types the steps give, one for each column a step names.
    pub(super) fn typed(&self) -> usize {
        let of = |s: &Shape| if let Shape::Types(t) = s { t.len() } else { 0 };
        self.steps.iter().map(of).sum()
    }

    /// Whether every column is kept, in its place.
    pub(super) fn keeps_all(&self) -> bool {
        let same = |s: &Shape| matches!(s, Shape::Rename(_) | Shape::Types(_));
        self.steps.iter().all(same)
    }

    /// `columns` as the steps leave them; `None` when what a step makes of them is the evaluator's to say:
    /// a column that is not there or named twice, two columns of one name, a second type, no column left.
    pub(super) fn of<T>(&self, columns: Vec<Shaped<T>>) -> Option<Vec<Shaped<T>>> {
        self.steps
            .iter()
            .try_fold(columns, |columns, step| step.of(columns))
    }
}

impl<T> Shaped<T> {
    pub(super) fn new(name: String, column: T) -> Self {
        Shaped {
            column,
            name,
            to: None,
        }
    }
}

impl Shape {
    fn of<T>(&self, mut columns: Vec<Shaped<T>>) -> Option<Vec<Shaped<T>>> {
        let mut places: HashMap<String, usize> = HashMap::with_capacity(columns.len());
        for (at, c) in columns.iter().enumerate() {
            if places.insert(c.name.clone(), at).is_some() {
                return None;
            }
        }
        // the place of each column named, none of them twice
        let mut taken = vec![false; columns.len()];
        let mut place = |name: &str| {
            let at = *places.get(name)?;
            let taken = taken.get_mut(at)?;
            (!std::mem::replace(taken, true)).then_some(at)
        };
        match self {
            Shape::Rename(pairs) => {
                // (the names are those before the step: two columns may exchange theirs)
                for (old, new) in pairs {
                    let at = place(old)?;
                    columns.get_mut(at)?.name.clone_from(new);
                }
                let mut names = HashSet::with_capacity(columns.len());
                columns
                    .iter()
                    .all(|c| names.insert(c.name.as_str()))
                    .then_some(())?;
                return Some(columns);
            }
            Shape::Types(types) => {
                for (name, to) in types {
                    let at = place(name)?;
                    let held = &mut columns.get_mut(at)?.to;
                    // (the type it has already changes nothing)
                    let same = |t: &MType| {
                        Step::of(t)
                            .zip(Step::of(to))
                            .is_some_and(|(a, b)| a == b && t.kind != Kind::Any)
                    };
                    match held {
                        None => *held = Some(to.clone()),
                        Some(t) if same(t) => {}
                        Some(_) => return None,
                    }
                }
                return Some(columns);
            }
            Shape::Keep(_) | Shape::Drop(_) | Shape::Order(_) => {}
        }
        let (Shape::Keep(names) | Shape::Drop(names) | Shape::Order(names)) = self else {
            return None;
        };
        let named: Vec<usize> = names.iter().map(|n| place(n)).collect::<Option<_>>()?;
        let order: Vec<usize> = match self {
            Shape::Keep(_) => named,
            Shape::Drop(_) => {
                let others = taken.iter().enumerate().filter(|(_, taken)| !**taken);
                others.map(|(at, _)| at).collect()
            }
            _ => {
                let mut next = named.into_iter();
                let all = taken.iter().enumerate();
                all.map(|(at, taken)| if *taken { next.next() } else { Some(at) })
                    .collect::<Option<_>>()?
            }
        };
        let mut columns: Vec<Option<Shaped<T>>> = columns.into_iter().map(Some).collect();
        let kept: Option<Vec<Shaped<T>>> = order
            .into_iter()
            .map(|at| columns.get_mut(at).and_then(Option::take))
            .collect();
        // (a table without columns is the evaluator's)
        kept.filter(|kept| !kept.is_empty())
    }
}

/// `top` as one of the steps of [`Shape`], with the language of its conversions, and the table it is made of;
/// `Some(None)`: another step; `None`: its arguments are the evaluator's to read.
#[expect(
    clippy::type_complexity,
    reason = "a step, its language and its table, or why there is none"
)]
fn shape<'e>(
    steps: &Steps<'e>,
    interp: &mut Interp,
    top: &'e Expr,
) -> Option<Option<(Shape, Option<CultureInfo>, &'e Expr)>> {
    if let (Some(types), input) = types_step(steps, interp, top)? {
        return Some(Some((Shape::Types(types.ops), Some(types.culture), input)));
    }
    let made: [(&str, fn(Vec<String>) -> Shape); 3] = [
        ("Table.SelectColumns", Shape::Keep),
        ("Table.RemoveColumns", Shape::Drop),
        ("Table.ReorderColumns", Shape::Order),
    ];
    for (name, made) in made {
        if let Some(args) = steps.call(interp, top, name) {
            // (what to do of a column that is missing is the evaluator's)
            let [input, names] = args else { return None };
            let names = names_of(&steps.value(interp, Some(names))?)?;
            return Some(Some((made(names), None, steps.resolve(input))));
        }
    }
    let Some(args) = steps.call(interp, top, "Table.RenameColumns") else {
        return Some(None);
    };
    let [input, renamed] = args else { return None };
    let list = steps.value(interp, Some(renamed))?;
    let text = |v: Option<&Value>| match v {
        Some(Value::Text(t)) => Some(t.to_string()),
        _ => None,
    };
    let pairs = super::lib::table::pairs(&list).ok()?;
    let pairs = pairs.iter().map(|p| Some((text(p.first())?, text(p.get(1))?)));
    let pairs = pairs.collect::<Option<_>>()?;
    Some(Some((Shape::Rename(pairs), None, steps.resolve(input))))
}

/// A name, or a list of names.
fn names_of(v: &Value) -> Option<Vec<String>> {
    match v {
        Value::Text(t) => Some(vec![t.to_string()]),
        Value::List(l) => l
            .iter()
            .map(|v| match v {
                Value::Text(t) => Some(t.to_string()),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

/// A type step's conversion as a worker thread carries it: an [`MType`] holds `Rc`s, so the
/// thread gets a plain type's kind and facet and builds its own.
#[derive(Clone, Copy, PartialEq)]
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
    /// Where the numbers its type step changes are noted.
    pub(super) losing: Option<Losing>,
}

/// [`convert::losing`] of the step to `to`, for the caller of `opts`.
pub(super) fn losing(opts: &SourceOptions, name: &str, to: Option<&MType>) -> Option<Losing> {
    convert::losing(opts.trace.as_ref(), name, to?)
}

impl Conv {
    /// The column, the numbers its type step changes noted for the caller of `opts`.
    pub(super) fn noted(mut self, opts: &SourceOptions) -> Self {
        self.losing = losing(opts, &self.name, self.to.as_ref());
        self
    }

    /// A column of M type `mtype` (its type in the table), converted by the type step to `to`
    /// when that names it. `None` for a type that does not load (the evaluator reports it).
    pub(super) fn new(name: String, mtype: &MType, to: Option<MType>) -> Option<Self> {
        // a step to the type the column has changes nothing, but to one of numbers that rounds or refuses some
        let same = |t: &MType| {
            (t.kind, t.facet) == (mtype.kind, mtype.facet) && t.fields.is_none() && t.ext.is_none()
        };
        let holds_all = |t: &MType| {
            let whole = matches!(t.facet, Facet::Int64 | Facet::Int32);
            t.kind != Kind::Number || whole || matches!(t.facet, Facet::None | Facet::Double | Facet::Single)
        };
        let to = to.filter(|t| !same(t) || t.kind == Kind::Any || !holds_all(t));
        let mtype = to.as_ref().unwrap_or(mtype);
        let declared = super::column_type(mtype).ok()?;
        let kind = mtype.date_kind();
        Some(Conv {
            name,
            declared,
            to,
            kind,
            losing: None,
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
            convert::note_changed(self.losing.as_ref(), &m, culture);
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
