//! The supported subset of the M standard library.
//!
//! Every function is pure: no network, no environment, no clock. File access
//! (`File.Contents`, `Folder.*`) is limited to the allow-list in `SourceOptions`.

use std::collections::HashMap;
use std::rc::Rc;

use super::described::Meta;
use super::eval::{Interp, whole};
use super::value::{
    Facet, Func, Kind, MType, Native, Num, Record, Res, Table, Value, Values, err_about, expr_err,
};

pub(crate) mod access;
pub(crate) mod arrow;
pub(crate) mod binfmt;
pub(crate) mod clock;
pub(crate) mod columns;
pub(crate) mod criteria;
mod csv_forms;
pub(crate) mod cube;
pub(crate) mod datetime;
pub(crate) mod delta;
pub(crate) mod delta_log;
pub(crate) mod delta_prune;
pub(crate) mod delta_rows;
pub(crate) mod delta_vector;
pub(crate) mod duckdb;
pub(crate) mod exprtree;
pub(crate) mod extra;
pub(crate) mod files;
pub(crate) mod fuzzy;
mod generated;
pub(crate) mod grouped;
pub(crate) mod host;
pub(crate) mod infer;
pub(crate) mod list;
pub(crate) mod list_more;
pub(crate) mod lookup;
pub(crate) mod misc;
pub(crate) mod misc_more;
pub(crate) mod native_query;
pub(crate) mod number;
pub(crate) mod odbc;
pub(crate) mod oledb;
pub(crate) mod parquet;
pub(crate) mod parquet_meta;
pub(crate) mod partition;
pub(crate) mod pdf_tables;
pub(crate) mod profile;
pub(crate) mod random;
pub(crate) mod rdata;
pub(crate) mod reshape;
pub(crate) mod script;
pub(crate) mod sorting;
pub(crate) mod source;
pub(crate) mod spatial;
pub(crate) mod table;
pub(crate) mod table_more;
pub(crate) mod text;
pub(crate) mod totals;
pub(crate) mod traits;
pub(crate) mod types;
pub(crate) mod unfold;
pub(crate) mod uri;
pub(crate) mod views;
pub(crate) mod webpage;
pub(crate) mod xmldoc;

/// A library function implemented in Rust.
pub(crate) struct Builtin {
    pub name: &'static str,
    pub min: usize,
    pub max: usize,
    /// Called with exactly `max` arguments (missing optional ones are null).
    pub f: fn(&mut Interp, &[Value]) -> Res<Value>,
    /// What it gets of its arguments' metadata.
    pub meta: Meta,
}

impl Builtin {
    /// The function, given `meta` of its arguments' metadata.
    pub const fn with(self, meta: Meta) -> Self {
        Self { meta, ..self }
    }
}

impl std::fmt::Debug for Builtin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

/// Shorthand for the function tables.
pub(crate) const fn b(
    name: &'static str,
    min: usize,
    max: usize,
    f: fn(&mut Interp, &[Value]) -> Res<Value>,
) -> Builtin {
    Builtin {
        name,
        min,
        max,
        f,
        meta: Meta::Dropped,
    }
}

/// The functions by name. Made once: an evaluation has an interpreter for each of its threads.
pub(crate) fn table() -> &'static HashMap<&'static str, &'static Builtin> {
    static TABLE: std::sync::OnceLock<HashMap<&'static str, &'static Builtin>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut m = HashMap::new();
        for group in [
            table::FUNCS,
            list::FUNCS,
            text::FUNCS,
            number::FUNCS,
            datetime::FUNCS,
            misc::FUNCS,
            source::FUNCS,
            files::FUNCS,
            list_more::FUNCS,
            table_more::FUNCS,
            misc_more::FUNCS,
            clock::FUNCS,
            extra::FUNCS,
            types::FUNCS,
            binfmt::FUNCS,
            uri::FUNCS,
            xmldoc::FUNCS,
            random::FUNCS,
            views::FUNCS,
            fuzzy::FUNCS,
            cube::FUNCS,
            partition::FUNCS,
            profile::FUNCS,
            traits::FUNCS,
            host::FUNCS,
            exprtree::FUNCS,
            spatial::FUNCS,
            infer::FUNCS,
            webpage::FUNCS,
            parquet::FUNCS,
            parquet_meta::FUNCS,
            native_query::FUNCS,
            arrow::FUNCS,
            pdf_tables::FUNCS,
            access::FUNCS,
            odbc::FUNCS,
            oledb::FUNCS,
            rdata::FUNCS,
            delta::FUNCS,
        ] {
            for f in group {
                m.insert(f.name, f);
            }
        }
        m
    })
}

/// The primitive type each parameter of a builtin must have, from BIcraft's catalogue
/// (`bicraft-mlang`, the types Desktop's engine reports): `None` for `any`; else the kind and
/// whether null is accepted (a nullable type, or an optional parameter left out).
type ParamKinds = Vec<Option<(Kind, bool)>>;

fn param_kinds() -> &'static HashMap<&'static str, ParamKinds> {
    static KINDS: std::sync::OnceLock<HashMap<&'static str, ParamKinds>> = std::sync::OnceLock::new();
    KINDS.get_or_init(|| {
        bicraft_mlang::functions()
            .iter()
            .map(|f| {
                let kinds = f
                    .params
                    .iter()
                    .map(|p| {
                        let (nullable, name) = match p.ty.strip_prefix("nullable ") {
                            Some(t) => (true, t),
                            None => (false, p.ty),
                        };
                        match super::parser::primitive(name)? {
                            Kind::Any => None,
                            k => Some((k, nullable || p.optional)),
                        }
                    })
                    .collect();
                (f.name, kinds)
            })
            .collect()
    })
}

/// The name M uses for a primitive kind in conversion errors (`DateTime`, `Text`).
pub(crate) fn kind_title(k: Kind) -> &'static str {
    match k {
        Kind::Any | Kind::AnyNonNull => "Any",
        Kind::None => "None",
        Kind::Null => "Null",
        Kind::Logical => "Logical",
        Kind::Number => "Number",
        Kind::Text => "Text",
        Kind::Date => "Date",
        Kind::DateTime => "DateTime",
        Kind::DateTimeZone => "DateTimeZone",
        Kind::Time => "Time",
        Kind::Duration => "Duration",
        Kind::Binary => "Binary",
        Kind::List => "List",
        Kind::Record => "Record",
        Kind::Table => "Table",
        Kind::Function => "Function",
        Kind::Type => "Type",
    }
}

/// The kind [`kind_title`] writes so; `None` for a word that is not a type's name.
fn titled(title: &str) -> Option<Kind> {
    const NAMED: [Kind; 14] = [
        Kind::Logical,
        Kind::Number,
        Kind::Text,
        Kind::Date,
        Kind::DateTime,
        Kind::DateTimeZone,
        Kind::Time,
        Kind::Duration,
        Kind::Binary,
        Kind::List,
        Kind::Record,
        Kind::Table,
        Kind::Function,
        Kind::Type,
    ];
    NAMED.into_iter().find(|k| kind_title(*k) == title)
}

/// Checks a builtin's arguments against its parameter types before it runs, as M does: a value
/// of another kind, or null for a parameter that does not take null, is a conversion error.
/// Stored errors pass through (the function raises them when it reads them).
pub(crate) fn check_args(b: &Builtin, args: &[Value]) -> Res<()> {
    let Some(kinds) = param_kinds().get(b.name) else {
        return Ok(());
    };
    for (v, k) in args.iter().zip(kinds) {
        let Some((kind, nullable)) = *k else { continue };
        let ok = match v {
            Value::Error(_) => true,
            Value::Null => nullable,
            _ => kind == Kind::AnyNonNull || v.kind() == kind,
        };
        if !ok {
            return conv_err(v, kind_title(kind));
        }
    }
    Ok(())
}

fn num(n: f64) -> Value {
    Value::num(n)
}

/// Library constants: enumerations and type names.
pub(crate) fn constant(name: &str, interp: &Interp) -> Option<Value> {
    let ty = |k: Kind| Some(Value::ty(MType::prim(k)));
    let facet = |f: Facet| Some(Value::ty(MType::facet(Kind::Number, f)));
    match name {
        "Order.Ascending"
        | "JoinKind.Inner"
        | "MissingField.Error"
        | "GroupKind.Local"
        | "QuoteStyle.None"
        | "Compression.GZip"
        | "BinaryEncoding.Base64"
        | "Occurrence.First"
        | "RoundingMode.Up"
        | "Precision.Double"
        | "Day.Sunday"
        | "ExtraValues.List"
        | "JoinAlgorithm.Dynamic"
        | "CsvStyle.QuoteAfterDelimiter"
        | "ByteOrder.LittleEndian"
        | "BinaryOccurrence.Optional" => Some(num(0.0)),
        "Order.Descending"
        | "JoinKind.LeftOuter"
        | "MissingField.Ignore"
        | "GroupKind.Global"
        | "QuoteStyle.Csv"
        | "Compression.Deflate"
        | "BinaryEncoding.Hex"
        | "Occurrence.Last"
        | "RoundingMode.Down"
        | "Precision.Decimal"
        | "Day.Monday"
        | "ExtraValues.Error"
        | "CsvStyle.QuoteAlways"
        | "ByteOrder.BigEndian"
        | "BinaryOccurrence.Required" => Some(num(1.0)),
        "JoinKind.RightOuter"
        | "MissingField.UseNull"
        | "Occurrence.All"
        | "RoundingMode.AwayFromZero"
        | "Day.Tuesday"
        | "ExtraValues.Ignore"
        | "Compression.Snappy"
        | "BinaryOccurrence.Repeating" => Some(num(2.0)),
        "JoinKind.FullOuter" | "RoundingMode.TowardZero" | "Day.Wednesday" | "Compression.Brotli" => {
            Some(num(3.0))
        }
        "JoinKind.LeftAnti" | "RoundingMode.ToEven" | "Day.Thursday" | "Compression.LZ4" => Some(num(4.0)),
        "JoinKind.RightAnti" | "Day.Friday" | "Compression.Zstandard" => Some(num(5.0)),
        "Day.Saturday" | "JoinKind.LeftSemi" => Some(num(6.0)),
        "JoinKind.RightSemi" => Some(num(7.0)),
        // the values the reference pages of these enumerations list
        "RelativePosition.FromStart" | "JoinSide.Left" => Some(num(0.0)),
        "RelativePosition.FromEnd"
        | "JoinSide.Right"
        | "BufferMode.Eager"
        | "TraceLevel.Critical"
        | "JoinAlgorithm.PairwiseHash" => Some(num(1.0)),
        "BufferMode.Delayed" | "TraceLevel.Error" | "JoinAlgorithm.SortMerge" => Some(num(2.0)),
        "JoinAlgorithm.LeftHash" => Some(num(3.0)),
        "TraceLevel.Warning" | "JoinAlgorithm.RightHash" => Some(num(4.0)),
        "JoinAlgorithm.LeftIndex" => Some(num(5.0)),
        "JoinAlgorithm.RightIndex" => Some(num(6.0)),
        "TraceLevel.Information" => Some(num(8.0)),
        "TraceLevel.Verbose" => Some(num(16.0)),
        "Compression.None" => Some(num(-1.0)),
        "BinaryEncoding.Type"
        | "BinaryOccurrence.Type"
        | "BufferMode.Type"
        | "ByteOrder.Type"
        | "Compression.Type"
        | "CsvStyle.Type"
        | "Day.Type"
        | "ExtraValues.Type"
        | "GroupKind.Type"
        | "JoinAlgorithm.Type"
        | "JoinKind.Type"
        | "JoinSide.Type"
        | "MissingField.Type"
        | "Occurrence.Type"
        | "Order.Type"
        | "Precision.Type"
        | "QuoteStyle.Type"
        | "RelativePosition.Type"
        | "RoundingMode.Type"
        | "TextEncoding.Type"
        | "TraceLevel.Type" => ty(Kind::Number),
        "RankKind.Competition" => Some(num(0.0)),
        "RankKind.Dense" | "PercentileMode.ExcelInc" => Some(num(1.0)),
        "RankKind.Ordinal" | "PercentileMode.ExcelExc" => Some(num(2.0)),
        "PercentileMode.SqlDisc" => Some(num(3.0)),
        "PercentileMode.SqlCont" => Some(num(4.0)),
        "RankKind.Type" | "PercentileMode.Type" => ty(Kind::Number),
        // the protocols of ApacheSpark.Tables and Spark.Tables, and ApacheHiveLLAP.Database's
        // Thrift transports, as Power BI Desktop 2.160.1233.0's shared environment gives them
        // (docs/formats/hiveserver2.md)
        "SparkProtocol.Standard" => Some(num(0.0)),
        "SparkProtocol.Azure" | "HiveProtocol.Standard" => Some(num(1.0)),
        "SparkProtocol.HTTP" | "HiveProtocol.HTTP" => Some(num(2.0)),
        "SparkProtocol.Type" | "HiveProtocol.Type" => ty(Kind::Number),
        // (Learn, *ODataOmitValues.Type*: a text)
        "ODataOmitValues.Nulls" => Some(Value::text("nulls")),
        "ODataOmitValues.Type" => ty(Kind::Text),
        "Number.PI" => Some(num(std::f64::consts::PI)),
        "Number.E" => Some(num(std::f64::consts::E)),
        "Number.Epsilon" => Some(num(f64::from_bits(1))),
        "Number.PositiveInfinity" => Some(num(f64::INFINITY)),
        "Number.NegativeInfinity" => Some(num(f64::NEG_INFINITY)),
        "Number.NaN" => Some(num(f64::NAN)),
        "TextEncoding.Utf8" => Some(num(65001.0)),
        "TextEncoding.Utf16" | "TextEncoding.Unicode" => Some(num(1200.0)),
        "TextEncoding.BigEndianUnicode" => Some(num(1201.0)),
        "TextEncoding.Windows" => Some(num(1252.0)),
        "TextEncoding.Ascii" => Some(num(20127.0)),
        "Culture.Current" => Some(Value::text(interp.culture.name.as_str())),
        "Comparer.Ordinal" => Some(native(Native::Comparer {
            ignore_case: false,
            culture: None,
        })),
        "Comparer.OrdinalIgnoreCase" => Some(native(Native::Comparer {
            ignore_case: true,
            culture: None,
        })),
        "RowExpression.Row" | "ItemExpression.Item" => Some(exprtree::parameter_node()),
        "Any.Type" => ty(Kind::Any),
        "None.Type" => ty(Kind::None),
        "Null.Type" => ty(Kind::Null),
        "Logical.Type" => ty(Kind::Logical),
        "Number.Type" => ty(Kind::Number),
        "Text.Type" => ty(Kind::Text),
        "Date.Type" => ty(Kind::Date),
        "DateTime.Type" => ty(Kind::DateTime),
        "DateTimeZone.Type" => ty(Kind::DateTimeZone),
        "Time.Type" => ty(Kind::Time),
        "Duration.Type" => ty(Kind::Duration),
        "Binary.Type" => ty(Kind::Binary),
        "List.Type" => ty(Kind::List),
        "Record.Type" => ty(Kind::Record),
        "Table.Type" => ty(Kind::Table),
        "Function.Type" => ty(Kind::Function),
        "Type.Type" => ty(Kind::Type),
        "Int64.Type" => facet(Facet::Int64),
        "Int32.Type" => facet(Facet::Int32),
        "Int16.Type" => facet(Facet::Int16),
        "Int8.Type" => facet(Facet::Int8),
        "Byte.Type" => facet(Facet::Byte),
        "Double.Type" => facet(Facet::Double),
        "Single.Type" => facet(Facet::Single),
        "Decimal.Type" => facet(Facet::Decimal),
        "Currency.Type" => facet(Facet::Currency),
        "Percentage.Type" => facet(Facet::Percentage),
        _ => None,
    }
}

pub(crate) fn native(n: Native) -> Value {
    Value::Function(Rc::new(Func::Native(n)))
}

pub(crate) fn call_native(interp: &mut Interp, n: &Native, args: Vec<Value>) -> Res<Value> {
    misc::call_native(interp, n, args)
}

// ---------------------------------------------------------------------------
// Argument helpers.

pub(crate) fn arg(args: &[Value], i: usize) -> &Value {
    args.get(i).unwrap_or(&Value::Null)
}

/// The error of a value that is not of the type `to`: a scalar is shown as M writes it, any other
/// by its type.
pub(crate) fn conv_err<T>(v: &Value, to: &str) -> Res<T> {
    let shown = match v {
        Value::Text(t) => Some(format!("\"{}\"", crate::value::truncate(t))),
        other => types::source_of(other),
    };
    let message = match shown {
        Some(shown) => format!("We cannot convert the value {shown} to type {to}."),
        None => format!(
            "We cannot convert a value of type {} to type {to}.",
            kind_title(v.kind())
        ),
    };
    let detail = match titled(to) {
        Some(kind) => Value::record(vec![
            ("Value", v.plain().clone()),
            ("Type", Value::ty(MType::prim(kind))),
        ]),
        None => Value::Null,
    };
    err_about("Expression.Error", message, detail)
}

/// The error of an argument outside the values it may have, its parameter named.
pub(crate) fn out_of_range<T>(name: &str, v: &Value) -> Res<T> {
    let message = format!("The '{name}' argument is out of range.");
    err_about("Expression.Error", message, v.clone())
}

/// The error of a record's field, or a table's column, given a name another one has.
pub(crate) fn name_taken<T>(name: &str) -> Res<T> {
    expr_err(format!("The field '{name}' already exists in the record."))
}

/// `r`, unless two of its fields have one name.
pub(crate) fn distinct_fields(r: Record) -> Res<Value> {
    let mut seen = std::collections::HashSet::with_capacity(r.names.len());
    if let Some(n) = r.names.iter().find(|n| !seen.insert(&***n)) {
        return name_taken(n);
    }
    drop(seen);
    Ok(Value::Record(Rc::new(r)))
}

pub(crate) fn text(v: &Value) -> Res<&str> {
    match v {
        Value::Text(t) => Ok(t),
        other => conv_err(other, "Text"),
    }
}

pub(crate) fn opt_text(v: &Value) -> Res<Option<&str>> {
    match v {
        Value::Null => Ok(None),
        other => text(other).map(Some),
    }
}

/// The text a `FromText` function reads; `None` for a null and for an empty text, which both give null.
pub(crate) fn text_read(v: &Value) -> Res<Option<&str>> {
    Ok(opt_text(v)?.filter(|t| !t.is_empty()))
}

pub(crate) fn number(v: &Value) -> Res<f64> {
    match v {
        Value::Number(n) => Ok(n.f()),
        other => conv_err(other, "Number"),
    }
}

/// A number argument as it is (double or decimal).
pub(crate) fn opt_num(v: &Value) -> Res<Option<Num>> {
    match v {
        Value::Null => Ok(None),
        Value::Number(n) => Ok(Some(*n)),
        other => conv_err(other, "Number"),
    }
}

/// `Precision.Decimal` (1) in an optional precision argument.
pub(crate) fn decimal_precision(v: &Value) -> Res<bool> {
    Ok(opt_number(v)? == Some(1.0))
}

pub(crate) fn opt_number(v: &Value) -> Res<Option<f64>> {
    match v {
        Value::Null => Ok(None),
        other => number(other).map(Some),
    }
}

/// A whole, non-negative count.
pub(crate) fn count(v: &Value) -> Res<usize> {
    position(v, "count")
}

/// A whole, non-negative argument, `name` in its error.
pub(crate) fn position(v: &Value, name: &str) -> Res<usize> {
    match whole(number(v)?) {
        Some(i) if i >= 0 => Ok(usize::try_from(i).unwrap_or(usize::MAX)),
        _ => out_of_range(name, v),
    }
}

pub(crate) fn int(v: &Value) -> Res<i64> {
    let n = number(v)?;
    match whole(n) {
        Some(i) => Ok(i),
        None => expr_err(format!("The number {n} must be a whole number.")),
    }
}

pub(crate) fn list(v: &Value) -> Res<&Rc<Values>> {
    match v {
        Value::List(l) => Ok(l),
        other => conv_err(other, "List"),
    }
}

pub(crate) fn tbl(v: &Value) -> Res<&Rc<Table>> {
    match v {
        Value::Table(t) => Ok(t),
        other => conv_err(other, "Table"),
    }
}

pub(crate) fn record(v: &Value) -> Res<&Rc<Record>> {
    match v {
        Value::Record(r) => Ok(r),
        other => conv_err(other, "Record"),
    }
}

pub(crate) fn func(v: &Value) -> Res<&Value> {
    match v {
        Value::Function(_) => Ok(v),
        other => conv_err(other, "Function"),
    }
}

pub(crate) fn mtype(v: &Value) -> Res<MType> {
    match v {
        Value::Type(t) => Ok((**t).clone()),
        Value::Null => Ok(MType::any()),
        other => conv_err(other, "Type"),
    }
}

/// A list of texts, or one text treated as a one-item list.
pub(crate) fn names(v: &Value) -> Res<Vec<Rc<str>>> {
    match v {
        Value::Text(t) => Ok(vec![t.clone()]),
        Value::List(l) => l
            .iter()
            .map(|x| match x {
                Value::Text(t) => Ok(t.clone()),
                other => conv_err(other, "Text"),
            })
            .collect(),
        other => conv_err(other, "List"),
    }
}

/// The items of a list, raising any stored error.
pub(crate) fn items(v: &Value) -> Res<Vec<Value>> {
    list(v)?.iter().map(|x| x.clone().check()).collect()
}

/// A culture argument: text, or an options record with a `Culture` field.
pub(crate) fn culture_arg(interp: &Interp, v: &Value) -> Res<super::convert::CultureInfo> {
    Ok(match v {
        Value::Null => interp.culture.clone(),
        Value::Text(t) => interp.culture.named(t),
        Value::Record(r) => match r.get("Culture") {
            Some(Value::Text(t)) => interp.culture.named(t),
            _ => interp.culture.clone(),
        },
        other => return conv_err(other, "Text"),
    })
}
