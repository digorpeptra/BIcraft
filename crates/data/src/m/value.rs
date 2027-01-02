//! Runtime values of the M evaluator.

use std::io::{Read, Seek, SeekFrom};
use std::rc::Rc;

use super::ast::{Expr, Param};
use super::cols::Rows;
use super::decimal::Dec;
use super::eval::Env;
use super::held::{Held, let_go};

/// An M number: a double, or an exact decimal (literals, parsed text and the functions that
/// keep them; see `docs/formats/data-sources.md`, *Numbers*). Arithmetic operators,
/// comparisons and most functions work on the double.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Num {
    F(f64),
    D(Dec),
}

impl Num {
    /// The number as a double (decimals convert the way .NET Framework does).
    pub fn f(self) -> f64 {
        match self {
            Num::F(x) => x,
            Num::D(d) => d.to_f64(),
        }
    }

    /// The number as a decimal: decimals as they are, doubles converted (15 significant
    /// digits). `None` for NaN, infinities and doubles beyond the decimal range.
    pub fn dec(self) -> Option<Dec> {
        match self {
            Num::F(x) => Dec::from_f64(x),
            Num::D(d) => Some(d),
        }
    }

    /// A number written as text, as Power Query reads literals, number text, JSON and Excel
    /// cells: a decimal when it has more than 15 significant digits or more than 15 decimal
    /// places and fits a decimal (`123456789012345678`, `0.1234567890123456789`, `1e-16`;
    /// extra digits rounded), else a double (`2.50`, `1e-15`, `1e30`).
    pub fn parse(s: &str) -> Option<Num> {
        match plain_real(s) {
            Some(x) => Some(Num::F(x)),
            None => Num::parse_any(s),
        }
    }

    /// [`Num::parse`] of a text of any form.
    fn parse_any(s: &str) -> Option<Num> {
        match Dec::parse(s) {
            Some(d) => Some(Num::classify(d, || s.parse::<f64>().ok())),
            None => s.parse::<f64>().ok().map(Num::F),
        }
    }

    /// An exact value: a decimal when it needs more than 15 digits (see [`Num::parse`]), else
    /// the double `as_f64` gives (the decimal's own conversion when it gives none).
    pub fn classify(d: Dec, as_f64: impl FnOnce() -> Option<f64>) -> Num {
        if d.significant_digits() > 15 || d.scale() > 15 {
            Num::D(d)
        } else {
            Num::F(as_f64().unwrap_or_else(|| d.to_f64()))
        }
    }

    /// An integer: a double up to 15 digits, else a decimal when it fits.
    pub fn int(i: i128) -> Num {
        match Dec::from_i128(i) {
            Some(d) => Num::classify(d, || Some(i as f64)),
            None => Num::F(i as f64),
        }
    }

    pub fn neg(self) -> Num {
        match self {
            Num::F(x) => Num::F(-x),
            Num::D(d) => Num::D(d.neg()),
        }
    }
}

impl From<f64> for Num {
    fn from(x: f64) -> Self {
        Num::F(x)
    }
}

/// A catchable M error (`try` sees it as a record `[Reason, Message, Detail]`).
#[derive(Debug, Clone)]
pub(crate) struct MError {
    pub reason: String,
    pub message: String,
    pub detail: Value,
    /// `Message.Parameters`: the values an `Error.Record` was given for its message (null when none).
    pub parameters: Value,
    /// `ErrorCode`: the identifier an `Error.Record` was given (null when none).
    pub code: Value,
    /// Raised from a record of `Error.Record`: `try` shows its `Message.Format`,
    /// `Message.Parameters` and `ErrorCode` too, null when they were not given.
    pub described: bool,
    /// Raised from a record `Table.ViewError` (or `Value.ViewError`, `Binary.ViewError`) made: a
    /// view does not fall back to its own table when a handler raises it.
    pub view: bool,
    /// The file of several it comes from: said after its message to a person, not to M.
    pub file: Option<Rc<str>>,
}

impl Drop for MError {
    fn drop(&mut self) {
        let take = |v: &mut Value| std::mem::replace(v, Value::Null);
        let_go([
            take(&mut self.detail),
            take(&mut self.parameters),
            take(&mut self.code),
        ]);
    }
}

impl MError {
    /// The message for a person reading it outside M: a value that is not of its format is named
    /// after it, as M keeps it in the error's `Detail` only.
    pub fn told(&self) -> String {
        let shown = match &self.detail {
            _ if self.reason != "DataFormat.Error" => None,
            Value::Text(t) => Some(format!("\"{}\"", crate::value::truncate(t))),
            Value::Number(n) => Some(n.f().to_string()),
            _ => None,
        };
        let mut told = match shown {
            Some(shown) => format!("{} Details: {shown}", self.message),
            None => self.message.clone(),
        };
        if let Some(file) = &self.file {
            told.push_str(&format!(" (file: {file})"));
        }
        told
    }
}

/// The error of a field that `record` does not have, which its `Detail` gives.
pub(crate) fn missing_field<T>(name: &str, record: &Value) -> Res<T> {
    let message = format!("The field '{name}' of the record wasn't found.");
    err_about("Expression.Error", message, record.clone())
}

/// The error of a column that a table does not have: its name is the `Detail`.
pub(crate) fn missing_column<T>(name: &str) -> Res<T> {
    let message = format!("The column '{name}' of the table wasn't found.");
    err_about("Expression.Error", message, Value::text(name))
}

/// The error of an item read past the end of `items`, a list or a table, which its `Detail` gives.
pub(crate) fn not_enough<T>(items: &Value) -> Res<T> {
    let message = "There weren't enough elements in the enumeration to complete the operation.";
    err_about("Expression.Error", message, items.clone())
}

/// The error of one with more items than an operation takes.
pub(crate) fn too_many<T>(items: &Value) -> Res<T> {
    let message = "There were too many elements in the enumeration to complete the operation.";
    err_about("Expression.Error", message, items.clone())
}

/// Why an evaluation stopped: a catchable M error, or a fatal condition
/// (unsupported function, cap hit, sandbox violation) that `try` does not catch.
#[derive(Debug, Clone)]
pub(crate) enum Flow {
    Err(Rc<MError>),
    Fatal(crate::Error),
}

pub(crate) type Res<T> = Result<T, Flow>;

pub(crate) fn err<T>(reason: &str, message: impl Into<String>) -> Res<T> {
    err_about(reason, message, Value::Null)
}

/// The error of a key several rows of `t` have.
pub(crate) fn matched_twice<T>(t: &Table, key: &Record) -> Res<T> {
    let detail = Value::record(vec![
        ("Key", Value::Record(Rc::new(key.clone()))),
        ("Table", Value::Table(Rc::new(t.clone()))),
    ]);
    let message = "The key matched more than one row in the table.";
    err_about("Expression.Error", message, detail)
}

/// [`err`] about `detail`, the value its record's `Detail` gives.
pub(crate) fn err_about<T>(reason: &str, message: impl Into<String>, detail: Value) -> Res<T> {
    Err(Flow::Err(Rc::new(MError {
        reason: reason.into(),
        message: message.into(),
        detail,
        parameters: Value::Null,
        code: Value::Null,
        view: false,
        file: None,
        described: false,
    })))
}

pub(crate) fn expr_err<T>(message: impl Into<String>) -> Res<T> {
    err("Expression.Error", message)
}

pub(crate) fn fatal<T>(e: crate::Error) -> Res<T> {
    Err(Flow::Fatal(e))
}

pub(crate) fn unsupported<T>(what: impl std::fmt::Display) -> Res<T> {
    fatal(crate::Error::UnsupportedSource(what.to_string()))
}

/// Primitive type kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Any,
    AnyNonNull,
    None,
    Null,
    Logical,
    Number,
    Text,
    Date,
    DateTime,
    DateTimeZone,
    Time,
    Duration,
    Binary,
    List,
    Record,
    Table,
    Function,
    Type,
}

/// Number facets carried by the library type names (`Int64.Type`, `Currency.Type`, …).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Facet {
    None,
    Int64,
    Int32,
    Int16,
    Int8,
    Byte,
    Double,
    Single,
    Decimal,
    Currency,
    Percentage,
}

/// Record fields or table columns of a type: names and types, in order.
pub(crate) type Fields = Rc<Held<Vec<(Rc<str>, MType)>>>;

/// The values of a list or a record, however deep they nest.
pub(crate) type Values = Held<Vec<Value>>;

/// An M type value.
#[derive(Debug, Clone)]
pub(crate) struct MType {
    pub kind: Kind,
    pub nullable: bool,
    pub facet: Facet,
    /// Record fields or table columns.
    pub fields: Option<Fields>,
    /// What only some types carry: a list's item type, a record's optional fields and openness,
    /// a function's signature, a table's keys (G108).
    pub ext: Option<Rc<Held<TypeExt>>>,
}

/// The parts of a type beyond its kind and fields (`MType::ext`).
#[derive(Debug, Clone, Default)]
pub(crate) struct TypeExt {
    /// A list type's item type (`{number}`); `any` when absent.
    pub item: Option<MType>,
    /// The optional fields of a record type (`[optional a = number]`).
    pub optional: Vec<Rc<str>>,
    /// An open record type (`[a = number, ...]`).
    pub open: bool,
    /// A function type's parameters (name, type, optional) and return type.
    pub sig: Option<Rc<FnSig>>,
    /// A table type's keys: column names, and whether the key is primary.
    pub keys: Vec<(Vec<Rc<str>>, bool)>,
    /// A table type's partition key columns.
    pub partition: Option<Vec<Rc<str>>>,
    /// The facets `Type.ReplaceFacets` set, by name (`MaxLength`, `NativeTypeName`, …).
    pub facets: Vec<(&'static str, Value)>,
    /// A column of a connector's structured values ([`crate::connect::Source::structured`]): a
    /// model load leaves it out. Kept while a step keeps the column's type.
    pub structured: bool,
    /// The metadata of a type that is a part of another one, or a function's
    /// ([`Value::type_part`]).
    pub meta: Option<Value>,
}

impl TypeExt {
    /// Whether it says nothing.
    pub fn is_empty(&self) -> bool {
        self.item.is_none()
            && self.optional.is_empty()
            && !self.open
            && self.sig.is_none()
            && self.keys.is_empty()
            && self.partition.is_none()
            && self.facets.is_empty()
            && !self.structured
            && self.meta.is_none()
    }
}

/// A function type's signature.
#[derive(Debug, Clone)]
pub(crate) struct FnSig {
    pub params: Vec<(Rc<str>, MType, bool)>,
    pub returns: MType,
}

impl MType {
    pub fn prim(kind: Kind) -> Self {
        Self {
            kind,
            nullable: matches!(kind, Kind::Any | Kind::Null),
            facet: Facet::None,
            fields: None,
            ext: None,
        }
    }

    /// The type's name for [`crate::TableData::date_kind`]: a date/time type, a duration, a percentage.
    pub fn date_kind(&self) -> Option<crate::DateKind> {
        use crate::DateKind;
        Some(match self.kind {
            Kind::Number if self.facet == Facet::Percentage => DateKind::Percentage,
            Kind::Date => DateKind::Date,
            Kind::Time => DateKind::Time,
            Kind::DateTime => DateKind::DateTime,
            Kind::DateTimeZone => DateKind::DateTimeZone,
            Kind::Duration => DateKind::Duration,
            _ => return None,
        })
    }

    /// The type's extra parts (all empty when it has none).
    pub fn ext(&self) -> TypeExt {
        self.ext.as_ref().map(|e| TypeExt::clone(e)).unwrap_or_default()
    }

    /// The type with its extra parts changed by `f`.
    pub fn with_ext(mut self, f: impl FnOnce(&mut TypeExt)) -> Self {
        let mut e = self.ext();
        f(&mut e);
        self.ext = Some(Rc::new(e.into()));
        self
    }

    /// A function type of the signature.
    pub fn function(sig: FnSig) -> Self {
        Self::prim(Kind::Function).with_ext(|e| e.sig = Some(Rc::new(sig)))
    }

    pub fn any() -> Self {
        Self::prim(Kind::Any)
    }

    pub fn facet(kind: Kind, facet: Facet) -> Self {
        Self {
            facet,
            ..Self::prim(kind)
        }
    }

    pub fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    pub fn table(cols: Vec<(Rc<str>, MType)>) -> Self {
        Self {
            fields: Some(Rc::new(cols.into())),
            ..Self::prim(Kind::Table)
        }
    }

    pub fn name(&self) -> &'static str {
        match self.kind {
            Kind::Any => "any",
            Kind::AnyNonNull => "anynonnull",
            Kind::None => "none",
            Kind::Null => "null",
            Kind::Logical => "logical",
            Kind::Number => "number",
            Kind::Text => "text",
            Kind::Date => "date",
            Kind::DateTime => "datetime",
            Kind::DateTimeZone => "datetimezone",
            Kind::Time => "time",
            Kind::Duration => "duration",
            Kind::Binary => "binary",
            Kind::List => "list",
            Kind::Record => "record",
            Kind::Table => "table",
            Kind::Function => "function",
            Kind::Type => "type",
        }
    }
}

/// A record: ordered fields.
#[derive(Debug, Clone)]
pub(crate) struct Record {
    pub names: Rc<Vec<Rc<str>>>,
    pub values: Values,
    /// Made by `Table.ViewError` (or `Value.ViewError`, `Binary.ViewError`): an error raised from
    /// it does not make a view fall back (`MError::view`). Any change to the record drops it.
    pub view_error: bool,
    /// The type `Value.ReplaceType` gave it, which any change to the record drops.
    pub ty: Option<Rc<MType>>,
}

impl Record {
    pub fn new(fields: Vec<(Rc<str>, Value)>) -> Self {
        let (names, values): (Vec<_>, Vec<_>) = fields.into_iter().unzip();
        Self {
            names: Rc::new(names),
            values: values.into(),
            view_error: false,
            ty: None,
        }
    }

    pub fn index(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| &**n == name)
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.index(name).and_then(|i| self.values.get(i))
    }
}

/// Where some fields are in the records of a list, looked up once for records that share their names.
#[derive(Default)]
pub(crate) struct Places {
    names: Option<Rc<Vec<Rc<str>>>>,
    at: Vec<Option<usize>>,
}

impl Places {
    /// The values of `fields` in `r`, in their order.
    pub fn values<'r>(
        &mut self,
        r: &'r Record,
        fields: &[Rc<str>],
    ) -> impl Iterator<Item = Option<&'r Value>> {
        if !self.names.as_ref().is_some_and(|n| Rc::ptr_eq(n, &r.names)) {
            self.at = fields.iter().map(|f| r.index(f)).collect();
            self.names = Some(Rc::clone(&r.names));
        }
        self.at.iter().map(|at| r.values.get((*at)?))
    }
}

/// One table column.
#[derive(Debug, Clone)]
pub(crate) struct Column {
    pub name: Rc<str>,
    pub ty: MType,
}

/// A table: typed columns and rows of values.
#[derive(Debug, Clone)]
pub(crate) struct Table {
    pub columns: Vec<Column>,
    pub rows: Rows,
    /// The table's keys (`Table.AddKey`): column names, and whether the key is primary.
    pub keys: Vec<(Vec<Rc<str>>, bool)>,
    /// The table's partition key columns (`Table.ReplacePartitionKey`, `Table.FromPartitions`).
    pub partition: Option<Vec<Rc<str>>>,
    /// The cube this table is the tabular view of (`Cube.*`, `lib::cube`); `None` for a plain table.
    pub cube: Option<Rc<super::lib::cube::Cube>>,
}

impl Table {
    pub fn index(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| &*c.name == name)
    }

    pub fn names(&self) -> Rc<Vec<Rc<str>>> {
        Rc::new(self.columns.iter().map(|c| c.name.clone()).collect())
    }

    pub fn ty(&self) -> MType {
        let t = MType::table(
            self.columns
                .iter()
                .map(|c| (c.name.clone(), c.ty.clone()))
                .collect(),
        );
        if self.keys.is_empty() && self.partition.is_none() {
            t
        } else {
            t.with_ext(|e| {
                e.keys = self.keys.clone();
                e.partition = self.partition.clone();
            })
        }
    }
}

/// Library functions implemented in Rust that carry data (returned by
/// `Splitter.*`, `Combiner.*`, `Comparer.*`, …).
#[derive(Debug, Clone)]
pub(crate) enum Native {
    /// `Splitter.SplitTextByDelimiter(delimiter, quoteStyle, csvStyle)`: the delimiter, whether
    /// quotes are read, and whether a quote opens a quoted part anywhere (`CsvStyle.QuoteAlways`)
    /// rather than only at the start of a field.
    SplitByDelimiter(Rc<str>, bool, bool),
    /// `Splitter.SplitTextByAnyDelimiter(delimiters, quoteStyle, startAtEnd)`.
    SplitByAnyDelimiter(Rc<Vec<Rc<str>>>, bool, bool),
    /// `Splitter.SplitByNothing()`.
    SplitByNothing,
    /// `Splitter.SplitTextByPositions(positions, startAtEnd)`.
    SplitByPositions(Rc<Vec<usize>>, bool),
    /// `Splitter.SplitTextByLengths(lengths, startAtEnd)`.
    SplitByLengths(Rc<Vec<usize>>, bool),
    /// `Splitter.SplitTextByEachDelimiter(delimiters, quoteStyle, startAtEnd)`.
    SplitByEachDelimiter(Rc<Vec<Rc<str>>>, bool, bool),
    /// `Splitter.SplitTextByRanges(ranges, startAtEnd)`: (offset, count) pairs.
    SplitByRanges(Rc<Vec<(usize, usize)>>, bool),
    /// `Splitter.SplitTextByRepeatedLengths(length, startAtEnd)`.
    SplitByRepeatedLengths(usize, bool),
    /// `Splitter.SplitTextByWhitespace(quoteStyle)`.
    SplitByWhitespace(bool),
    /// `Splitter.SplitTextByCharacterTransition(before, after)`.
    SplitByTransition(Rc<(super::lib::misc_more::CharTest, super::lib::misc_more::CharTest)>),
    /// `Combiner.CombineTextByDelimiter(delimiter, quoteStyle)`: the delimiter, and whether texts
    /// holding it are quoted (`QuoteStyle.Csv`).
    CombineByDelimiter(Rc<str>, bool),
    /// `Combiner.CombineTextByEachDelimiter(delimiters, quoteStyle)`.
    CombineByEachDelimiter(Rc<Vec<Rc<str>>>, bool),
    /// `Combiner.CombineTextByRanges`, `ByLengths` and `ByPositions`: (offset, length or whole)
    /// per text, written over the template.
    CombineByRanges(Rc<Vec<(usize, Option<usize>)>>, Rc<str>),
    /// `Comparer.FromCulture(culture, ignoreCase)` / `Comparer.Ordinal` /
    /// `Comparer.OrdinalIgnoreCase`.
    Comparer {
        ignore_case: bool,
        /// The culture's name; `None` for the ordinal comparers.
        culture: Option<Rc<str>>,
    },
    /// A reader built by the `BinaryFormat.*` combinators (`lib::binfmt`).
    BinaryFormat(Rc<super::lib::binfmt::Fmt>),
    /// `Function.From(type, function)`: a function of that type that calls `function` with its
    /// arguments as one list.
    Typed(Rc<MType>, Value),
    /// A measure of BIcraft's cube view (`lib::cube`): called with a table of facts, the sum of the
    /// column's numbers.
    CubeMeasure(Rc<str>),
    /// `Function.ScalarVector(type, vectorFunction)`: a function of that type that calls
    /// `vectorFunction` with a one-row table of its arguments (`lib::host`).
    ScalarVector(Rc<MType>, Value),
    /// A function of a connector's navigation table (an OData function import, `remote`).
    Remote(Rc<super::remote::RemoteFn>),
}

/// A function value.
#[derive(Debug)]
pub(crate) enum Func {
    Closure {
        params: Rc<Vec<Param>>,
        body: Rc<Expr>,
        env: Env,
    },
    Builtin(&'static super::lib::Builtin),
    Native(Native),
    /// A function of an allowed connector (`crate::connect`), by its M name.
    Connector(Rc<str>),
    /// A library name `#shared` lists that the evaluator has no function for (`eval::shared`):
    /// calling it resolves the name as a reference written in a query does (an allowed connector
    /// runs; otherwise that reference's error).
    Library(Rc<str>),
}

impl Drop for Func {
    fn drop(&mut self) {
        match self {
            Func::Closure { env, .. } => let_go(env.take()),
            Func::Native(n) => let_go(std::mem::replace(n, Native::SplitByNothing)),
            Func::Builtin(_) | Func::Connector(_) | Func::Library(_) => {}
        }
    }
}

/// How the bytes of a [`LazyFile`] are packed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Packing {
    Gzip,
    Deflate,
}

/// Most packings one in the other that are unpacked as they are read.
const MAX_PACKINGS: usize = 4;
/// A part of a file no longer than this is read when it is asked for: more than the end of a ZIP archive.
const SMALL_PART: u64 = 128 << 10;

/// A file `File.Contents` names or `Folder.Files` / `Folder.Contents` lists, or a part of one: read only
/// when its content is used.
#[derive(Debug, Clone)]
pub(crate) struct LazyFile {
    /// The resolved path (checked to lie under an allowed root when listed).
    pub path: std::path::PathBuf,
    /// Size cap (`Limits::max_bytes`).
    pub max: usize,
    /// The part of the file the bytes are (`Binary.Range`): where it starts and its length, within the
    /// file. `None`: the whole file.
    part: Option<(u64, u64)>,
    /// What unpacks the bytes as they are read (`Binary.Decompress`), in order.
    packings: Vec<Packing>,
}

impl LazyFile {
    /// The whole file at `path`, at most `max` bytes of it held.
    pub fn new(path: std::path::PathBuf, max: usize) -> Self {
        Self {
            path,
            max,
            part: None,
            packings: Vec::new(),
        }
    }

    /// These bytes unpacked, at most `max` of them held; `None` when they are packed too many times.
    pub fn unpacked(&self, how: Packing, max: usize) -> Option<Self> {
        let mut file = self.clone();
        file.max = max;
        file.packings.push(how);
        (file.packings.len() <= MAX_PACKINGS).then_some(file)
    }

    /// Whether the bytes are those of the whole file, as it is.
    pub fn is_whole(&self) -> bool {
        self.part.is_none() && self.packings.is_empty()
    }

    pub fn packings(&self) -> &[Packing] {
        &self.packings
    }

    /// Whether the bytes are a file of an archive: a part of the file, or deflated.
    pub fn is_archived(&self) -> bool {
        self.part.is_some() || self.packings.contains(&Packing::Deflate)
    }

    /// How many bytes of the file these are read from.
    pub fn stored(&self) -> std::io::Result<u64> {
        match self.part {
            Some((_, len)) => Ok(len),
            None => std::fs::metadata(&self.path).map(|m| m.len()),
        }
    }

    /// The bytes as they are read, from the first `most` stored at most.
    pub fn reader(&self, most: u64) -> std::io::Result<Box<dyn Read>> {
        let mut file = std::fs::File::open(&self.path)?;
        let len = match self.part {
            Some((at, len)) => {
                file.seek(SeekFrom::Start(at))?;
                len.min(most)
            }
            None => most,
        };
        let mut from: Box<dyn Read> = match len {
            u64::MAX => Box::new(file),
            _ => Box::new(file.take(len)),
        };
        for how in &self.packings {
            from = match how {
                Packing::Gzip => Box::new(crate::gunzip::Gunzip::new(from)?),
                Packing::Deflate => Box::new(crate::gunzip::Gunzip::bare(from)),
            };
        }
        Ok(from)
    }

    /// The first `n` bytes, and one more when there are more.
    fn start(&self, n: usize) -> Res<Vec<u8>> {
        let most = (n as u64).saturating_add(1);
        let mut out = Vec::new();
        let read = self
            .reader(u64::MAX)
            .and_then(|f| f.take(most).read_to_end(&mut out));
        match read {
            Ok(_) => Ok(out),
            Err(e) if !self.packings.is_empty() && e.kind() == std::io::ErrorKind::InvalidData => {
                err("DataFormat.Error", "The data could not be decompressed.")
            }
            Err(e) => {
                let shown = self.path.display();
                err("DataSource.Error", format!("Could not read file '{shown}': {e}."))
            }
        }
    }

    /// Checks the file as reading it does first: a file, within the size cap (its errors).
    fn check(&self) -> Res<()> {
        let size = self.size()?;
        if size > self.max as u64 {
            let shown = self.path.display();
            return fatal(crate::Error::LimitExceeded(format!(
                "file `{shown}` is larger than {} bytes{}",
                self.max,
                crate::why_whole(self.max)
            )));
        }
        Ok(())
    }

    /// The bytes stored, of a file (the errors of reading one that is not there).
    pub fn size(&self) -> Res<u64> {
        let shown = self.path.display().to_string();
        match std::fs::metadata(&self.path) {
            Ok(m) if m.is_file() => Ok(self.part.map_or(m.len(), |(_, len)| len)),
            Ok(_) => err("DataSource.Error", format!("'{shown}' is not a file.")),
            Err(e) => err("DataSource.Error", format!("Could not read file '{shown}': {e}.")),
        }
    }
}

/// The bytes of a `binary` value: in memory, a sandboxed file read on first use, or a
/// connector's content read on first use (`crate::connect::RemoteValue::Content`).
#[derive(Debug)]
pub(crate) struct Bin {
    bytes: std::cell::OnceCell<Rc<Vec<u8>>>,
    file: Option<LazyFile>,
    /// The file, kept open by the first small part read from it.
    open: std::cell::OnceCell<std::fs::File>,
    remote: Option<(std::sync::Arc<dyn crate::connect::LazyContent>, usize)>,
    /// What `Value.Metadata` gives (a web answer's status and headers): a record.
    pub metadata: Option<Value>,
}

impl Bin {
    fn held(bytes: Vec<u8>, metadata: Option<Value>) -> Self {
        let cell = std::cell::OnceCell::new();
        let _ = cell.set(Rc::new(bytes));
        Self {
            bytes: cell,
            file: None,
            open: std::cell::OnceCell::new(),
            remote: None,
            metadata,
        }
    }

    /// The same bytes without [`Bin::metadata`]; `None` when they are not read yet (such bytes have
    /// none).
    pub fn undescribed(&self) -> Option<Self> {
        let cell = std::cell::OnceCell::new();
        cell.set(Rc::clone(self.bytes.get()?)).ok()?;
        Some(Self {
            bytes: cell,
            file: None,
            open: std::cell::OnceCell::new(),
            remote: None,
            metadata: None,
        })
    }

    pub fn file(file: LazyFile) -> Self {
        Self {
            bytes: std::cell::OnceCell::new(),
            file: Some(file),
            open: std::cell::OnceCell::new(),
            remote: None,
            metadata: None,
        }
    }

    /// A connector's content, read the first time it is used, at most `max` bytes.
    pub fn remote(content: std::sync::Arc<dyn crate::connect::LazyContent>, max: usize) -> Self {
        Self {
            bytes: std::cell::OnceCell::new(),
            file: None,
            open: std::cell::OnceCell::new(),
            remote: Some((content, max)),
            metadata: None,
        }
    }

    /// The file the bytes are read from, when they are a sandboxed file not read yet: a reader
    /// that streams it (the first rows of `Csv.Document`, `Parquet.Document`) reads it there
    /// instead of holding it whole.
    pub fn file_path(&self) -> Option<&std::path::Path> {
        self.unread().filter(|f| f.is_whole()).map(|f| f.path.as_path())
    }

    /// The file, when its bytes are not read yet.
    pub fn unread(&self) -> Option<&LazyFile> {
        self.file.as_ref().filter(|_| self.bytes.get().is_none())
    }

    /// The file the bytes are from: one not read yet, or a part of one, read or not.
    pub fn origin(&self) -> Option<&LazyFile> {
        self.unread().or(self.file.as_ref().filter(|f| f.part.is_some()))
    }

    /// [`Bin::file_path`], checked as [`Bin::get`] checks the file before reading it (its
    /// errors): a reader that takes the file's parts from it (`Excel.Workbook`'s worksheets)
    /// instead of holding it whole.
    pub fn unread_file(&self) -> Res<Option<&std::path::Path>> {
        match self.unread().filter(|f| f.is_whole()) {
            Some(f) => {
                f.check()?;
                Ok(Some(&f.path))
            }
            None => Ok(None),
        }
    }

    /// How many bytes there are, when they are in a file not read yet and stored as they are: a file within
    /// the size cap, or a part of one ([`Bin::buffered`]).
    pub fn unread_size(&self) -> Res<Option<u64>> {
        match self.unread().filter(|f| f.packings.is_empty()) {
            Some(f) => {
                if f.is_whole() {
                    f.check()?;
                }
                f.size().map(Some)
            }
            None => Ok(None),
        }
    }

    /// `Binary.Buffer` of a file past the size cap: a part of it that is all of it, whose bytes stay there
    /// and whose own parts are read. `None`: the value is kept as it is.
    pub fn buffered(&self) -> Option<Self> {
        let f = self.unread().filter(|f| f.is_whole())?;
        let size = f.size().ok().filter(|n| *n > f.max as u64)?;
        Some(Self::file(LazyFile {
            part: Some((0, size)),
            ..f.clone()
        }))
    }

    /// The part of the bytes from `offset`, `count` at most, of a file not read yet and stored as it is:
    /// read now when it is small, else when it is used.
    pub fn part(&self, offset: u64, count: Option<u64>) -> Res<Option<Self>> {
        let Some(f) = self.unread().filter(|f| f.packings.is_empty()) else {
            return Ok(None);
        };
        let size = f.size()?;
        let offset = offset.min(size);
        let len = count.unwrap_or(u64::MAX).min(size.saturating_sub(offset));
        let at = f.part.map_or(0, |(at, _)| at).saturating_add(offset);
        let part = Self::file(LazyFile {
            part: Some((at, len)),
            ..f.clone()
        });
        if len > SMALL_PART {
            return Ok(Some(part));
        }
        if self.open.get().is_none()
            && let Ok(file) = std::fs::File::open(&f.path)
        {
            let _ = self.open.set(file);
        }
        let mut out = Vec::new();
        let read = self.open.get().map(|mut file| {
            file.seek(SeekFrom::Start(at))?;
            file.take(len).read_to_end(&mut out)
        });
        if !matches!(read, Some(Ok(_))) {
            return Ok(None);
        }
        let _ = part.bytes.set(Rc::new(out));
        Ok(Some(part))
    }

    /// The first `n` bytes at most, and whether they are all the bytes. A file not read yet is
    /// read only that far.
    pub fn head(&self, n: usize) -> Res<(Rc<Vec<u8>>, bool)> {
        if let Some(file) = self.unread() {
            let mut buf = file.start(n)?;
            let whole = buf.len() <= n;
            buf.truncate(n);
            return Ok((Rc::new(buf), whole));
        }
        let all = self.get()?;
        if all.len() <= n {
            return Ok((all, true));
        }
        Ok((Rc::new(all.get(..n).unwrap_or_default().to_vec()), false))
    }

    /// The bytes, reading the file the first time. A file that cannot be read is a catchable
    /// `DataSource.Error`; one over the size cap is fatal.
    pub fn get(&self) -> Res<Rc<Vec<u8>>> {
        if let Some(b) = self.bytes.get() {
            return Ok(Rc::clone(b));
        }
        if let Some((content, max)) = &self.remote {
            let data = content.read(*max).map_err(super::remote::flow)?;
            if data.len() > *max {
                return fatal(crate::Error::LimitExceeded(format!(
                    "a connector's content is larger than {max} bytes"
                )));
            }
            return Ok(Rc::clone(self.bytes.get_or_init(|| Rc::new(data))));
        }
        let Some(f) = &self.file else {
            return Ok(Rc::new(Vec::new()));
        };
        let shown = f.path.display().to_string();
        let too_large = || {
            fatal(crate::Error::LimitExceeded(format!(
                "file `{shown}` is larger than {} bytes{}",
                f.max,
                crate::why_whole(f.max)
            )))
        };
        if f.part.is_none() || f.packings.is_empty() {
            f.check()?;
        }
        if !f.is_whole() {
            let data = f.start(f.max)?;
            if data.len() > f.max {
                return fatal(crate::Error::LimitExceeded(format!(
                    "decompressed data is larger than {} bytes",
                    f.max
                )));
            }
            return Ok(Rc::clone(self.bytes.get_or_init(|| Rc::new(data))));
        }
        let data = match std::fs::read(&f.path) {
            Ok(d) if d.len() <= f.max => Rc::new(d),
            Ok(_) => return too_large(),
            Err(e) => return err("DataSource.Error", format!("Could not read file '{shown}': {e}.")),
        };
        Ok(Rc::clone(self.bytes.get_or_init(|| data)))
    }
}

/// How a [`LazyTable`] is read: run once, with the evaluator.
pub(crate) type MakeTable = Box<dyn FnOnce(&mut super::eval::Interp) -> Res<Rc<Table>>>;

/// A table of an open database file.
#[derive(Clone)]
pub(crate) enum Stored {
    Duckdb {
        db: Rc<bicraft_duckdb::Database>,
        schema: String,
        name: String,
    },
    Sqlite {
        db: Rc<bicraft_sqlite::Database>,
        name: String,
    },
}

/// A table read the first time it is used (the tables of an `Access.Database` navigation
/// table): its maker runs once and its outcome, rows or error, is kept, so a table that fails to
/// read fails only where it is used.
pub(crate) struct LazyTable {
    /// The database table it is, whole, when it is one the fast path reads (`fastdb`).
    stored: Option<Stored>,
    make: std::cell::RefCell<Option<MakeTable>>,
    done: std::cell::OnceCell<Res<Rc<Table>>>,
}

impl std::fmt::Debug for LazyTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LazyTable")
            .field("read", &self.done.get().is_some())
            .finish_non_exhaustive()
    }
}

impl LazyTable {
    pub fn new(make: MakeTable) -> Self {
        Self {
            stored: None,
            make: std::cell::RefCell::new(Some(make)),
            done: std::cell::OnceCell::new(),
        }
    }

    /// The same, of a table of a database file.
    pub fn of(stored: Stored, make: MakeTable) -> Self {
        Self {
            stored: Some(stored),
            ..Self::new(make)
        }
    }

    pub fn stored(&self) -> Option<&Stored> {
        self.stored.as_ref()
    }

    /// The table, once it was read.
    pub fn read(&self) -> Option<&Rc<Table>> {
        self.done.get()?.as_ref().ok()
    }

    /// The table, read on the first call.
    pub fn force(&self, interp: &mut super::eval::Interp) -> Res<Rc<Table>> {
        if let Some(r) = self.done.get() {
            return r.clone();
        }
        let make = self.make.try_borrow_mut().ok().and_then(|mut m| m.take());
        let Some(make) = make else {
            return expr_err("A table was used while it was being read.");
        };
        let r = make(interp);
        self.done.get_or_init(|| r).clone()
    }
}

/// An M value.
#[derive(Debug, Clone)]
pub(crate) enum Value {
    Null,
    Logical(bool),
    Number(Num),
    Text(Rc<str>),
    /// Days since 1899-12-30.
    Date(i64),
    /// Ticks of 100 ns since 1899-12-30T00:00.
    DateTime(i64),
    /// Local ticks since 1899-12-30T00:00 and the offset in minutes.
    DateTimeZone(i64, i32),
    /// Ticks since midnight.
    Time(i64),
    /// Ticks.
    Duration(i64),
    Binary(Rc<Bin>),
    List(Rc<Values>),
    Record(Rc<Record>),
    Table(Rc<Table>),
    Function(Rc<Func>),
    Type(Rc<MType>),
    /// An error stored inside a list, record or table; reading it raises it.
    Error(Rc<MError>),
    /// A table or navigation table of an allowed connector, fetched on first use (`remote.rs`).
    Remote(Rc<super::remote::Remote>),
    /// A table read on first use ([`LazyTable`]).
    Lazy(Rc<LazyTable>),
    /// A document query read through `#shared` or `#sections` (`eval::shared`), by its index
    /// among the evaluation's shared queries: evaluated when first read, in the same slot as a
    /// reference to it by name. The evaluator reads it before an expression's value or a
    /// function's argument is used, so only records, lists and tables hold one.
    QueryRef(usize),
    /// A record a connector reads the first time it is used ([`DeferredRecord`]): read where a
    /// [`Value::QueryRef`] is, so only records, lists and tables hold one.
    Deferred(Rc<DeferredRecord>),
    /// A value with metadata, its own or its items' (`described`): what an expression's value or a
    /// step's may be, never found inside a list, record or table nor given to a library function
    /// that has not asked for it.
    Described(Rc<super::described::Described>),
}

/// The record behind a [`Value::Deferred`] (`crate::connect::RemoteValue::Entity`): read once,
/// its outcome, record, null or error, kept.
pub(crate) struct DeferredRecord {
    read: std::sync::Arc<dyn crate::connect::LazyRecord>,
    connector: &'static str,
    done: std::cell::OnceCell<Res<Value>>,
}

impl std::fmt::Debug for DeferredRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeferredRecord")
            .field("read", &self.done.get().is_some())
            .finish_non_exhaustive()
    }
}

impl DeferredRecord {
    pub fn new(read: std::sync::Arc<dyn crate::connect::LazyRecord>, connector: &'static str) -> Self {
        Self {
            read,
            connector,
            done: std::cell::OnceCell::new(),
        }
    }

    /// The record (or null), read on the first call.
    pub fn force(&self, interp: &super::eval::Interp) -> Res<Value> {
        if let Some(r) = self.done.get() {
            return r.clone();
        }
        let r = match self.read.record() {
            Ok(Some(fields)) => super::remote::m_value(
                interp,
                self.connector,
                crate::connect::RemoteValue::Record(fields),
            ),
            Ok(None) => Ok(Value::Null),
            Err(e) => Err(super::remote::flow(e)),
        };
        self.done.get_or_init(|| r).clone()
    }
}

impl Value {
    /// A double.
    pub fn num(x: f64) -> Self {
        Self::Number(Num::F(x))
    }

    /// A decimal.
    pub fn dec(d: Dec) -> Self {
        Self::Number(Num::D(d))
    }

    /// A binary value holding `bytes`.
    pub fn bytes(bytes: Vec<u8>) -> Self {
        Self::Binary(Rc::new(Bin::held(bytes, None)))
    }

    /// [`Value::bytes`] with the record `metadata`.
    pub fn described_bytes(bytes: Vec<u8>, metadata: Value) -> Self {
        Self::Binary(Rc::new(Bin::held(bytes, Some(metadata))))
    }

    pub fn text(s: impl Into<Rc<str>>) -> Self {
        Self::Text(s.into())
    }

    pub fn list(v: Vec<Value>) -> Self {
        Self::List(Rc::new(v.into()))
    }

    pub fn record(fields: Vec<(&str, Value)>) -> Self {
        Self::Record(Rc::new(Record::new(
            fields.into_iter().map(|(n, v)| (Rc::from(n), v)).collect(),
        )))
    }

    pub fn table(t: Table) -> Self {
        Self::Table(Rc::new(t))
    }

    pub fn ty(t: MType) -> Self {
        Self::Type(Rc::new(t))
    }

    /// Raises a stored error; any other value passes through.
    pub fn check(self) -> Res<Value> {
        match self {
            Value::Error(e) => Err(Flow::Err(e)),
            v => Ok(v),
        }
    }

    /// Stores a result inside a container: catchable errors become error values.
    pub fn store(r: Res<Value>) -> Res<Value> {
        match r {
            Ok(v) => Ok(v),
            Err(Flow::Err(e)) => Ok(Value::Error(e)),
            Err(f) => Err(f),
        }
    }

    pub fn kind(&self) -> Kind {
        match self {
            Value::Null => Kind::Null,
            Value::Logical(_) => Kind::Logical,
            Value::Number(_) => Kind::Number,
            Value::Text(_) => Kind::Text,
            Value::Date(_) => Kind::Date,
            Value::DateTime(_) => Kind::DateTime,
            Value::DateTimeZone(..) => Kind::DateTimeZone,
            Value::Time(_) => Kind::Time,
            Value::Duration(_) => Kind::Duration,
            Value::Binary(_) => Kind::Binary,
            Value::List(_) => Kind::List,
            Value::Record(_) | Value::Deferred(_) => Kind::Record,
            Value::Table(_) | Value::Remote(_) | Value::Lazy(_) => Kind::Table,
            Value::Function(_) => Kind::Function,
            Value::Type(_) => Kind::Type,
            Value::Error(_) => Kind::None,
            Value::QueryRef(_) => Kind::Any,
            Value::Described(d) => d.value.kind(),
        }
    }

    pub fn type_name(&self) -> &'static str {
        MType::prim(self.kind()).name()
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }
}

/// The double a number of at most 15 digits (`-?` digits, then `.` and digits or not) reads as: its
/// digits and the power of ten are exact doubles, so their quotient is the nearest one to the
/// text's value.
pub(crate) fn plain_real(t: &str) -> Option<f64> {
    let (neg, digits) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t),
    };
    let (mut whole, mut n, mut point) = (0u64, 0usize, None);
    for c in digits.bytes() {
        match c {
            b'0'..=b'9' if n < 15 => {
                whole = whole * 10 + u64::from(c - b'0');
                n += 1;
            }
            b'.' if point.is_none() && n > 0 => point = Some(n),
            _ => return None,
        }
    }
    let decimals = n - point.unwrap_or(n);
    if n == 0 || (point.is_some() && decimals == 0) {
        return None;
    }
    let x = whole as f64 / super::csvrows::POW10_F.get(decimals)?;
    Some(if neg { -x } else { x })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::m::tests_fastexcel::Rng;

    /// A number read digit by digit is the double the evaluator's reading gives, bit for bit.
    #[test]
    fn plain_numbers_are_the_evaluators() {
        let mut rng = Rng(0x6c62_272e_07bb_0142);
        let mut read = 0;
        for _ in 0..200_000 {
            let mut s = String::from(["", "-", "+"][rng.below(9) / 4]);
            s.extend((0..rng.below(17)).map(|_| char::from(b'0' + rng.below(10) as u8)));
            if rng.below(3) > 0 {
                s.push('.');
                s.extend((0..rng.below(12)).map(|_| char::from(b'0' + rng.below(10) as u8)));
            }
            if rng.below(20) == 0 {
                s.push_str(["e2", ".", "-", " "][rng.below(4)]);
            }
            if let Some(x) = plain_real(&s) {
                let want = Num::parse_any(&s).map(|n| match n {
                    Num::F(x) => x.to_bits(),
                    Num::D(_) => panic!("{s} is a decimal"),
                });
                assert_eq!(Some(x.to_bits()), want, "{s}");
                read += 1;
            }
        }
        assert!(read > 50_000, "{read}");
    }
}
