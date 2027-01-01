//! Type functions of G108 (2026-11-30): `Type.*` over list, record, function and table types
//! (item type, fields and openness, signatures, keys, partition key, schema, union),
//! `Function.From`, `Expression.Constant`, `Expression.Identifier` and `Value.Optimize`, and the
//! types `Value.Type` gives functions and records. Each follows the behaviour its public Power
//! Query M reference page describes, written in our words in `docs/formats/data-sources.md`
//! ("Added in G108"); none was compared with Desktop.

use std::rc::Rc;

use super::table::col;
use super::{Builtin, arg, b, conv_err, count, func, items, list, native, record, text};
use crate::m::ast::Param;
use crate::m::cols::Rows;
use crate::m::convert;
use crate::m::described::Meta;
use crate::m::eval::{Interp, TICKS_PER_DAY, TICKS_PER_HOUR, TICKS_PER_MINUTE, TICKS_PER_SECOND};
use crate::m::value::{
    Column, Facet, Fields, FnSig, Func, Kind, MType, Native, Record, Res, Table, Value, expr_err,
    missing_column,
};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Type.AddTableKey", 3, 3, add_table_key),
    b("Type.ClosedRecord", 1, 1, closed_record),
    b("Type.ForFunction", 2, 2, for_function).with(Meta::Whole),
    b("Type.ForRecord", 2, 2, for_record).with(Meta::Whole),
    b("Type.FunctionParameters", 1, 1, function_parameters).with(Meta::Items(&[])),
    b(
        "Type.FunctionRequiredParameters",
        1,
        1,
        function_required_parameters,
    ),
    b("Type.FunctionReturn", 1, 1, function_return),
    b("Type.IsOpenRecord", 1, 1, is_open_record),
    b("Type.ListItem", 1, 1, list_item),
    b("Type.OpenRecord", 1, 1, open_record),
    b("Type.RecordFields", 1, 1, record_fields).with(Meta::Items(&[])),
    b("Type.ReplaceTableKeys", 2, 2, replace_table_keys),
    b("Type.ReplaceTablePartitionKey", 2, 2, replace_partition_key),
    b("Type.TableKeys", 1, 1, table_keys),
    b("Type.TablePartitionKey", 1, 1, partition_key),
    b("Type.TableRow", 1, 1, table_row),
    b("Type.TableSchema", 1, 1, table_schema),
    b("Type.Union", 1, 1, union),
    b("Function.From", 2, 2, function_from).with(Meta::Whole),
    b("Expression.Constant", 1, 1, expression_constant),
    b("Expression.Identifier", 1, 1, expression_identifier),
    b("Value.Optimize", 1, 1, optimize),
    b("Table.AddKey", 3, 3, table_add_key),
    b("Table.ReplaceKeys", 2, 2, table_replace_keys),
    b("Table.Keys", 1, 1, table_keys_of),
    b("Type.Facets", 1, 1, facets),
    b("Type.ReplaceFacets", 2, 2, replace_facets),
];

/// A required type argument.
pub(super) fn type_arg(v: &Value) -> Res<MType> {
    match v {
        Value::Type(t) => Ok((**t).clone()),
        other => conv_err(other, "Type"),
    }
}

/// A type argument that becomes a part of another type, which keeps its metadata.
fn part_arg(v: &Value) -> Res<MType> {
    match v.as_type_part() {
        Some(t) => Ok(t),
        None => type_arg(v.plain()),
    }
}

/// A type argument of the given kind (`record type`, `table type`, …).
pub(crate) fn kind_arg(v: &Value, kind: Kind, what: &str) -> Res<MType> {
    let t = type_arg(v)?;
    if t.kind == kind { Ok(t) } else { conv_err(v, what) }
}

/// A type as the catalogue writes it (`nullable text`, `anynonnull`).
fn catalogue_type(s: &str) -> MType {
    let (nullable, name) = match s.strip_prefix("nullable ") {
        Some(n) => (true, n),
        None => (false, s),
    };
    let t = MType::prim(crate::m::parser::primitive(name).unwrap_or(Kind::Any));
    if nullable { t.nullable() } else { t }
}

/// The type of a function value: a library function's signature from the catalogue, a function
/// written in M from its parameters (untyped ones are `any`; the return type is `any`), the type
/// `Function.From` gave; otherwise the plain function type.
pub(crate) fn function_type(f: &Func) -> MType {
    match f {
        Func::Builtin(b) => catalogue_function(b.name),
        Func::Library(name) => catalogue_function(name),
        Func::Closure { params, .. } => MType::function(FnSig {
            params: params
                .iter()
                .map(|p: &Param| {
                    (
                        p.name.clone(),
                        p.ty.clone().unwrap_or_else(MType::any),
                        p.optional,
                    )
                })
                .collect(),
            returns: MType::any(),
        }),
        Func::Native(Native::Typed(t, _) | Native::ScalarVector(t, _)) => (**t).clone(),
        Func::Native(Native::Remote(f)) => (*f.ty).clone(),
        Func::Native(_) | Func::Connector(_) => MType::prim(Kind::Function),
    }
}

/// The type of the library function `name`: its signature from the catalogue, else the plain
/// function type. Built once per thread and function, so the function's type is one value: it
/// equals itself and no other function's (`eval::types_equal`).
fn catalogue_function(name: &str) -> MType {
    thread_local! {
        static TYPES: std::cell::RefCell<std::collections::HashMap<&'static str, MType>> =
            std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let Some(c) = bicraft_mlang::function(name) else {
        return MType::prim(Kind::Function);
    };
    let build = || {
        MType::function(FnSig {
            params: c
                .params
                .iter()
                .map(|p| (Rc::from(p.name), catalogue_type(p.ty), p.optional))
                .collect(),
            returns: catalogue_type(c.returns),
        })
    };
    TYPES
        .try_with(|t| match t.try_borrow_mut() {
            Ok(mut t) => t.entry(c.name).or_insert_with(build).clone(),
            Err(_) => build(),
        })
        .unwrap_or_else(|_| build())
}

/// The type of a record value: a closed record type whose fields are `any`.
pub(crate) fn record_type(r: &Record) -> MType {
    MType {
        fields: Some(Rc::new(
            r.names.iter().map(|n| (n.clone(), MType::any())).collect(),
        )),
        ..MType::prim(Kind::Record)
    }
}

// ---------------------------------------------------------------------------------------------
// Records
// ---------------------------------------------------------------------------------------------

/// A record type is open when written with `...`; the primitive `record` type is open.
fn is_open(t: &MType) -> bool {
    t.fields.is_none() || t.ext.as_ref().is_some_and(|e| e.open)
}

fn with_openness(t: MType, open: bool) -> MType {
    let fields = t.fields.clone().unwrap_or_default();
    MType {
        fields: Some(fields),
        ..t
    }
    .with_ext(|e| e.open = open)
}

fn is_open_record(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::Logical(is_open(&kind_arg(
        arg(a, 0),
        Kind::Record,
        "record type",
    )?)))
}

fn open_record(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = kind_arg(arg(a, 0), Kind::Record, "record type")?;
    Ok(Value::ty(with_openness(t, true)))
}

fn closed_record(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = kind_arg(arg(a, 0), Kind::Record, "record type")?;
    Ok(Value::ty(with_openness(t, false)))
}

/// `Type.RecordFields`: each field as `[Type = …, Optional = …]`.
fn record_fields(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = kind_arg(arg(a, 0), Kind::Record, "record type")?;
    let optional = t.ext().optional;
    let fields = t.fields.as_deref().map(|f| f.to_vec()).unwrap_or_default();
    Ok(Value::Record(Rc::new(Record::new(
        fields
            .into_iter()
            .map(|(n, ty)| {
                let opt = optional.contains(&n);
                let v = Value::record(vec![
                    ("Type", Value::type_part(ty)),
                    ("Optional", Value::Logical(opt)),
                ]);
                (n, v.gathered())
            })
            .collect(),
    ))))
}

/// `Type.ForRecord(fields, open)`: `fields` maps each name to `[Type = …, Optional = …]`.
fn for_record(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let fields = record(&arg(a, 0).woven())?.clone();
    let open = match arg(a, 1).plain() {
        Value::Logical(b) => *b,
        other => return conv_err(other, "Logical"),
    };
    let mut out = Vec::with_capacity(fields.names.len());
    let mut optional = Vec::new();
    for (n, v) in fields.names.iter().zip(fields.values.iter()) {
        let spec = record(&v.clone().check()?.woven())?.clone();
        let Some(ty) = spec.get("Type") else {
            return expr_err(format!("The field '{n}' needs a Type."));
        };
        let ty = part_arg(&ty.clone().check()?)?;
        match spec
            .get("Optional")
            .map(|o| o.clone().bare().check())
            .transpose()?
        {
            Some(Value::Logical(true)) => optional.push(n.clone()),
            Some(Value::Logical(false)) => {}
            Some(other) => return conv_err(&other, "Logical"),
            None => return expr_err(format!("The field '{n}' needs an Optional value.")),
        }
        out.push((n.clone(), ty));
    }
    Ok(Value::ty(
        MType {
            fields: Some(Rc::new(out.into())),
            ..MType::prim(Kind::Record)
        }
        .with_ext(|e| {
            e.optional = optional;
            e.open = open;
        }),
    ))
}

// ---------------------------------------------------------------------------------------------
// Lists, functions
// ---------------------------------------------------------------------------------------------

fn list_item(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = kind_arg(arg(a, 0), Kind::List, "list type")?;
    Ok(Value::type_part(t.ext().item.unwrap_or_else(MType::any)))
}

/// The signature of a function type; the primitive `function` type has no parameter and
/// returns `any`.
fn signature(v: &Value) -> Res<FnSig> {
    let t = kind_arg(v, Kind::Function, "function type")?;
    Ok(match t.ext().sig {
        Some(s) => (*s).clone(),
        None => FnSig {
            params: Vec::new(),
            returns: MType::any(),
        },
    })
}

fn function_parameters(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let sig = signature(arg(a, 0))?;
    Ok(Value::Record(Rc::new(Record::new(
        sig.params
            .into_iter()
            .map(|(n, t, _)| (n, Value::type_part(t)))
            .collect(),
    ))))
}

fn function_required_parameters(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let sig = signature(arg(a, 0))?;
    Ok(Value::num(sig.params.iter().filter(|p| !p.2).count() as f64))
}

fn function_return(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::type_part(signature(arg(a, 0))?.returns))
}

/// `Type.ForFunction([ReturnType = …, Parameters = [name = type, …]], min)`: the first `min`
/// parameters are required, the others optional.
fn for_function(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let sig = record(&arg(a, 0).woven())?.clone();
    let field = |name: &str| match sig.get(name) {
        Some(v) => v.clone().check(),
        None => expr_err(format!("The signature needs a {name} field.")),
    };
    let returns = part_arg(&field("ReturnType")?)?;
    let params = record(&field("Parameters")?.woven())?.clone();
    let min = count(arg(a, 1).plain())?;
    if min > params.names.len() {
        return expr_err(format!(
            "The function type has {} parameters, fewer than the {min} required.",
            params.names.len()
        ));
    }
    let mut out = Vec::with_capacity(params.names.len());
    for (i, (n, v)) in params.names.iter().zip(params.values.iter()).enumerate() {
        out.push((n.clone(), part_arg(&v.clone().check()?)?, i >= min));
    }
    Ok(Value::ty(MType::function(FnSig { params: out, returns })))
}

/// `Function.From(type, function)`: a function of the type; its arguments reach `function` as
/// one list.
fn function_from(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let whole = arg(a, 0);
    let t = kind_arg(whole.plain(), Kind::Function, "function type")?;
    let f = func(arg(a, 1).plain())?.clone();
    let made = native(Native::Typed(Rc::new(t), f));
    Ok(match whole.as_type_part() {
        // the type's metadata is the function's documentation
        Some(t) if t.ext().meta.is_some() => made.given(t),
        _ => made,
    })
}

/// Calls a `Function.From` function: the argument count must fit its type.
pub(crate) fn call_typed(interp: &mut Interp, t: &MType, f: &Value, args: Vec<Value>) -> Res<Value> {
    let params = t.ext().sig.map(|s| s.params.clone()).unwrap_or_default();
    let required = params.iter().filter(|p| !p.2).count();
    if args.len() < required || args.len() > params.len() {
        return expr_err(format!(
            "{} arguments were passed to a function which expects {}.",
            args.len(),
            crate::m::eval::arity_text(required, params.len())
        ));
    }
    interp.call(f, vec![Value::list(args)])
}

// ---------------------------------------------------------------------------------------------
// Tables
// ---------------------------------------------------------------------------------------------

fn table_type(v: &Value) -> Res<MType> {
    kind_arg(v, Kind::Table, "table type")
}

fn columns(t: &MType) -> Vec<(Rc<str>, MType)> {
    t.fields.as_deref().map(|f| f.to_vec()).unwrap_or_default()
}

/// The table type's row: a closed record type of its columns.
fn table_row(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = table_type(arg(a, 0))?;
    Ok(Value::ty(match t.fields {
        Some(f) => MType {
            fields: Some(f),
            ..MType::prim(Kind::Record)
        },
        None => MType::prim(Kind::Record),
    }))
}

/// `Type.TableSchema`: `Table.Schema` of an empty table of the type.
fn table_schema(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = table_type(arg(a, 0))?;
    let cols: Vec<Column> = columns(&t).into_iter().map(|(n, ty)| col(n, ty)).collect();
    let empty = Value::table(Table {
        columns: cols,
        rows: Rows::default(),
        keys: Vec::new(),
        partition: None,
        cube: None,
    });
    super::table_more::schema(interp, &[empty])
}

fn key_record(cols: &[Rc<str>], primary: bool) -> Value {
    Value::record(vec![
        (
            "Columns",
            Value::list(cols.iter().map(|c| Value::Text(c.clone())).collect()),
        ),
        ("Primary", Value::Logical(primary)),
    ])
}

fn table_keys(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = table_type(arg(a, 0))?;
    Ok(Value::list(
        t.ext().keys.iter().map(|(c, p)| key_record(c, *p)).collect(),
    ))
}

/// Key columns: texts naming columns of the type (when it lists its columns).
fn key_columns(t: &MType, v: &Value) -> Res<Vec<Rc<str>>> {
    let mut out = Vec::new();
    for c in items(v)? {
        let name: Rc<str> = text(&c)?.into();
        if let Some(f) = &t.fields
            && !f.iter().any(|(n, _)| *n == name)
        {
            return missing_column(&name);
        }
        out.push(name);
    }
    Ok(out)
}

fn with_keys(t: MType, keys: Vec<(Vec<Rc<str>>, bool)>) -> Res<Value> {
    if keys.iter().filter(|k| k.1).count() > 1 {
        return expr_err("A table type can have only one primary key.");
    }
    Ok(Value::ty(t.with_ext(|e| e.keys = keys)))
}

fn add_table_key(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = table_type(arg(a, 0))?;
    let keys = added_key(&t, a)?;
    with_keys(t, keys)
}

/// The type's keys with the key of `Type.AddTableKey`'s / `Table.AddKey`'s arguments 1 and 2.
fn added_key(t: &MType, a: &[Value]) -> Res<Vec<(Vec<Rc<str>>, bool)>> {
    let cols = key_columns(t, arg(a, 1))?;
    let primary = match arg(a, 2) {
        Value::Logical(b) => *b,
        other => return conv_err(other, "Logical"),
    };
    let mut keys = t.ext().keys;
    keys.push((cols, primary));
    Ok(keys)
}

/// `Type.ReplaceTableKeys(type, keys)`: each key a record `[Columns = {…}, Primary = …]`.
fn replace_table_keys(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = table_type(arg(a, 0))?;
    let keys = keys_arg(&t, arg(a, 1))?;
    with_keys(t, keys)
}

/// Key records `[Columns = {…}, Primary = …]` over the columns of a table type.
fn keys_arg(t: &MType, v: &Value) -> Res<Vec<(Vec<Rc<str>>, bool)>> {
    let mut keys = Vec::new();
    for k in items(v)? {
        let r = record(&k)?.clone();
        let Some(cols) = r.get("Columns") else {
            return expr_err("A key needs a Columns field.");
        };
        let cols = key_columns(t, &cols.clone().check()?)?;
        let primary = match r.get("Primary").map(|p| p.clone().check()).transpose()? {
            Some(Value::Logical(b)) => b,
            Some(other) => return conv_err(&other, "Logical"),
            None => return expr_err("A key needs a Primary field."),
        };
        keys.push((cols, primary));
    }
    if keys.iter().filter(|k| k.1).count() > 1 {
        return expr_err("A table type can have only one primary key.");
    }
    Ok(keys)
}

/// A table value with other keys (its columns and rows kept).
fn table_with_keys(t: &Table, keys: Vec<(Vec<Rc<str>>, bool)>) -> Res<Value> {
    if keys.iter().filter(|k| k.1).count() > 1 {
        return expr_err("A table type can have only one primary key.");
    }
    Ok(Value::table(Table {
        columns: t.columns.clone(),
        rows: t.rows.clone(),
        keys,
        partition: t.partition.clone(),
        cube: None,
    }))
}

/// `Table.AddKey(table, columns, isPrimary)`: the table, its type carrying one more key (BIcraft
/// does not check that the key's values are unique).
fn table_add_key(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = super::tbl(arg(a, 0))?.clone();
    let keys = added_key(&t.ty(), a)?;
    table_with_keys(&t, keys)
}

/// `Table.ReplaceKeys(table, keys)`.
fn table_replace_keys(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = super::tbl(arg(a, 0))?.clone();
    let keys = keys_arg(&t.ty(), arg(a, 1))?;
    table_with_keys(&t, keys)
}

/// `Table.Keys(table)`: `[Columns, Primary]` per key.
fn table_keys_of(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = super::tbl(arg(a, 0))?;
    Ok(Value::list(
        t.keys.iter().map(|(c, p)| key_record(c, *p)).collect(),
    ))
}

fn partition_key(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = table_type(arg(a, 0))?;
    Ok(match t.ext().partition {
        Some(cols) => Value::list(cols.into_iter().map(Value::Text).collect()),
        None => Value::Null,
    })
}

fn replace_partition_key(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = table_type(arg(a, 0))?;
    let key = match arg(a, 1) {
        Value::Null => None,
        v => {
            list(v)?;
            Some(key_columns(&t, v)?)
        }
    };
    Ok(Value::ty(t.with_ext(|e| e.partition = key)))
}

// ---------------------------------------------------------------------------------------------
// Union
// ---------------------------------------------------------------------------------------------

/// `Type.Union(types)`: the narrowest type every value of the types has, as BIcraft works it
/// out: `none` types add nothing; types of one kind give that kind (nullable when one is, the
/// facet when all share it, the fields when all have the same names, each field the union of
/// its types); types of several kinds give `any` (`anynonnull` when none is nullable).
fn union(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let mut types = Vec::new();
    for v in items(arg(a, 0))? {
        types.push(type_arg(&v)?);
    }
    Ok(Value::ty(union_of(&types)))
}

fn union_of(types: &[MType]) -> MType {
    let parts: Vec<&MType> = types.iter().filter(|t| t.kind != Kind::None).collect();
    let Some(first) = parts.first() else {
        return MType::prim(Kind::None);
    };
    let nullable = parts.iter().any(|t| t.nullable || t.kind == Kind::Null);
    let kinds: Vec<Kind> = parts
        .iter()
        .map(|t| t.kind)
        .filter(|k| *k != Kind::Null)
        .collect();
    let Some(kind) = kinds.first().copied() else {
        return MType::prim(Kind::Null);
    };
    if kinds.iter().any(|k| *k != kind) || matches!(kind, Kind::Any | Kind::AnyNonNull) {
        return if nullable {
            MType::any()
        } else {
            MType::prim(Kind::AnyNonNull)
        };
    }
    let typed: Vec<&&MType> = parts.iter().filter(|t| t.kind == kind).collect();
    let facet = if typed.iter().all(|t| t.facet == first.facet) {
        first.facet
    } else {
        Facet::None
    };
    let fields = match typed.first().and_then(|t| t.fields.clone()) {
        Some(f0) if typed.iter().all(|t| same_names(t.fields.as_ref(), &f0)) => Some(Rc::new(
            f0.iter()
                .map(|(n, _)| {
                    let each: Vec<MType> = typed
                        .iter()
                        .filter_map(|t| {
                            t.fields
                                .as_ref()?
                                .iter()
                                .find(|(m, _)| m == n)
                                .map(|(_, ty)| ty.clone())
                        })
                        .collect();
                    (n.clone(), union_of(&each))
                })
                .collect(),
        )),
        _ => None,
    };
    let mut t = MType {
        facet,
        fields,
        ..MType::prim(kind)
    };
    t.nullable = nullable;
    t
}

fn same_names(f: Option<&Fields>, want: &[(Rc<str>, MType)]) -> bool {
    f.is_some_and(|f| f.len() == want.len() && f.iter().zip(want).all(|(a, b)| a.0 == b.0))
}

// ---------------------------------------------------------------------------------------------
// Expressions
// ---------------------------------------------------------------------------------------------

fn expression_identifier(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::text(bicraft_mlang::identifier(text(arg(a, 0))?)))
}

/// A number as M source: `#nan`, `#infinity`, `-#infinity`, else its shortest decimal form.
fn number_source(n: f64) -> String {
    if n.is_nan() {
        "#nan".into()
    } else if n.is_infinite() {
        if n > 0.0 {
            "#infinity".into()
        } else {
            "-#infinity".into()
        }
    } else {
        format!("{n}")
    }
}

/// A text as an M text literal: quotes doubled, control characters as `#(cr)`, `#(lf)`,
/// `#(tab)` or `#(XXXX)`. A `#(` stays as it is, unlike in [`crate::m::sources::text_literal`].
fn text_source(t: &str) -> String {
    let mut s = String::with_capacity(t.len() + 2);
    s.push('"');
    for c in t.chars() {
        match c {
            '"' => s.push_str("\"\""),
            '\r' => s.push_str("#(cr)"),
            '\n' => s.push_str("#(lf)"),
            '\t' => s.push_str("#(tab)"),
            c if c.is_control() => s.push_str(&format!("#({:04X})", u32::from(c))),
            c => s.push(c),
        }
    }
    s.push('"');
    s
}

fn seconds(t: i64) -> String {
    number_source((t % TICKS_PER_MINUTE) as f64 / TICKS_PER_SECOND as f64)
}

/// `Expression.Constant(value)`: a primitive value written as M source.
fn expression_constant(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let v = arg(a, 0).clone().check()?;
    match source_of(&v) {
        Some(s) => Ok(Value::text(s)),
        None => expr_err(format!(
            "Expression.Constant takes a primitive value, not a {}.",
            v.type_name()
        )),
    }
}

/// A primitive value as M source; `None` for any other.
pub(super) fn source_of(v: &Value) -> Option<String> {
    let date = |d: i64| {
        let (y, m, dd) = convert::ymd(d);
        format!("{y}, {m}, {dd}")
    };
    let time = |t: i64| {
        let (h, m) = (t / TICKS_PER_HOUR, t / TICKS_PER_MINUTE % 60);
        format!("{h}, {m}, {}", seconds(t))
    };
    let s = match v {
        Value::Null => "null".into(),
        Value::Logical(b) => b.to_string(),
        Value::Number(n) => number_source(n.f()),
        Value::Text(t) => text_source(t),
        Value::Date(d) => format!("#date({})", date(*d)),
        Value::DateTime(ticks) => {
            let (d, t) = convert::split_ticks(*ticks);
            format!("#datetime({}, {})", date(d), time(t))
        }
        Value::DateTimeZone(ticks, off) => {
            let (d, t) = convert::split_ticks(*ticks);
            format!(
                "#datetimezone({}, {}, {}, {})",
                date(d),
                time(t),
                off / 60,
                off % 60
            )
        }
        Value::Time(t) => format!("#time({})", time(*t)),
        Value::Duration(ticks) => {
            let sign = if *ticks < 0 { -1 } else { 1 };
            let m = ticks.unsigned_abs();
            let part = |x: u64| sign * i64::try_from(x).unwrap_or(i64::MAX);
            let secs =
                number_source(sign as f64 * (m % TICKS_PER_MINUTE as u64) as f64 / TICKS_PER_SECOND as f64);
            format!(
                "#duration({}, {}, {}, {secs})",
                part(m / TICKS_PER_DAY as u64),
                part(m / TICKS_PER_HOUR as u64 % 24),
                part(m / TICKS_PER_MINUTE as u64 % 60)
            )
        }
        _ => return None,
    };
    Some(s)
}

/// `Value.Optimize(value)`: a hint for engines that fold queries; the value comes back as it is.
fn optimize(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(arg(a, 0).clone())
}

// ---------------------------------------------------------------------------------------------
// Facets
// ---------------------------------------------------------------------------------------------

/// The facets a type may carry (the facet columns of `Table.Schema`) and the kind of each value.
pub(crate) const FACETS: [(&str, Kind); 9] = [
    ("NumericPrecisionBase", Kind::Number),
    ("NumericPrecision", Kind::Number),
    ("NumericScale", Kind::Number),
    ("DateTimePrecision", Kind::Number),
    ("MaxLength", Kind::Number),
    ("IsVariableLength", Kind::Logical),
    ("NativeTypeName", Kind::Text),
    ("NativeDefaultExpression", Kind::Text),
    ("NativeExpression", Kind::Text),
];

/// A facet's value on a type (null when not set).
pub(crate) fn facet_value(t: &MType, name: &str) -> Value {
    t.ext
        .as_deref()
        .and_then(|e| e.facets.iter().find(|(n, _)| *n == name))
        .map_or(Value::Null, |(_, v)| v.clone())
}

/// `Type.Facets(type)`: a record of every facet, null where the type sets none. The named number
/// types (`Int64.Type`, …) set none.
fn facets(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = type_arg(arg(a, 0))?;
    Ok(Value::record(
        FACETS.iter().map(|(n, _)| (*n, facet_value(&t, n))).collect(),
    ))
}

/// `Type.ReplaceFacets(type, facets)`: the type with exactly the facets of the record (an unknown
/// facet, or a value of the wrong kind, is an error; null fields are not set).
fn replace_facets(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = type_arg(arg(a, 0))?;
    let r = record(arg(a, 1))?.clone();
    let mut set = Vec::new();
    for (n, v) in r.names.iter().zip(r.values.iter()) {
        let Some((name, kind)) = FACETS.iter().find(|(f, _)| **f == **n) else {
            return expr_err(format!("'{n}' is not a type facet."));
        };
        let v = v.clone().check()?;
        if v.is_null() {
            continue;
        }
        if v.kind() != *kind {
            return conv_err(&v, crate::m::lib::kind_title(*kind));
        }
        set.push((*name, v));
    }
    Ok(Value::ty(t.with_ext(|e| e.facets = set)))
}
