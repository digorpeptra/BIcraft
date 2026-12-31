//! `Record.*`, `Value.*`, `Binary.*`, `Text.FromBinary`, `Lines.*`,
//! `Splitter.*`, `Combiner.*`, `Replacer.*`, `Comparer.*`, `Error.Record`.

use crate::m::described::Meta;
use std::io::Read;
use std::rc::Rc;

use super::misc_more::{
    CharTest, opt_bool, rev, split_at_transitions, split_quoted, split_whitespace, splitter_steps,
};
use super::{
    Builtin, arg, b, conv_err, count, culture_arg, decimal_precision, func, items, list, mtype, name_taken,
    names, native, opt_number, opt_text, record, text,
};
use crate::m::ast::BinOp;
use crate::m::convert;
use crate::m::eval::{Interp, conforms, values_equal};
use crate::m::lib::table::make;
use crate::m::value::{
    Bin, Column, Kind, MError, MType, Native, Num, Packing, Record, Res, Value, err, expr_err, fatal,
    missing_field, unsupported,
};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Record.Field", 2, 2, field).with(Meta::Items(&[])),
    b("Record.FieldOrDefault", 2, 3, field_or_default).with(Meta::Items(&[2])),
    b("Record.FieldNames", 1, 1, field_names),
    b("Record.FieldValues", 1, 1, field_values).with(Meta::Items(&[])),
    b("Record.ToList", 1, 1, field_values).with(Meta::Items(&[])),
    b("Record.FieldCount", 1, 1, field_count),
    b("Record.HasFields", 2, 2, has_fields),
    b("Record.AddField", 3, 4, add_field).with(Meta::Items(&[2])),
    b("Record.RemoveFields", 2, 3, remove_fields).with(Meta::Items(&[])),
    b("Record.RenameFields", 2, 3, rename_fields).with(Meta::Items(&[])),
    b("Record.SelectFields", 2, 3, select_fields).with(Meta::Items(&[])),
    b("Record.TransformFields", 2, 3, transform_fields).with(Meta::Items(&[])),
    b("Record.Combine", 1, 1, record_combine).with(Meta::Nested),
    b("Record.ToTable", 1, 1, record_to_table),
    b("Record.FromList", 2, 2, record_from_list).with(Meta::Items(&[])),
    b("Record.FromTable", 1, 1, record_from_table),
    b("Value.Is", 2, 2, value_is),
    b("Value.As", 2, 2, value_as),
    b("Value.ReplaceType", 2, 2, replace_type).with(Meta::First(&[1])),
    b("Value.Metadata", 1, 1, metadata).with(Meta::Whole),
    b("Value.RemoveMetadata", 1, 2, remove_metadata).with(Meta::Whole),
    b("Value.FromText", 1, 2, value_from_text),
    b("Value.Add", 2, 3, value_add),
    b("Value.Subtract", 2, 3, value_subtract),
    b("Value.Multiply", 2, 3, value_multiply),
    b("Value.Divide", 2, 3, value_divide),
    b("Diagnostics.Trace", 3, 4, trace),
    b("Error.Record", 1, 5, error_record),
    b("Function.Invoke", 2, 2, invoke).with(Meta::Items(&[])),
    b("Expression.Evaluate", 1, 2, evaluate),
    b("Comparer.FromCulture", 1, 2, comparer_from_culture),
    b("Comparer.Equals", 3, 3, comparer_equals),
    b("Binary.FromText", 1, 2, binary_from_text),
    b("Binary.ToText", 1, 2, binary_to_text),
    b("Binary.FromList", 1, 1, binary_from_list),
    b("Binary.ToList", 1, 1, binary_to_list),
    b("Binary.Length", 1, 1, binary_length),
    b("Binary.Buffer", 1, 1, binary_buffer),
    b("Binary.Decompress", 2, 2, decompress),
    b("#binary", 1, 1, hash_binary),
    b("Text.FromBinary", 1, 2, text_from_binary),
    b("Text.ToBinary", 1, 3, text_to_binary),
    b("Lines.FromText", 1, 3, lines_from_text),
    b("Lines.FromBinary", 1, 4, lines_from_binary),
    b("Lines.ToText", 1, 2, lines_to_text),
    b("Splitter.SplitTextByDelimiter", 1, 3, split_by_delimiter),
    b("Splitter.SplitTextByAnyDelimiter", 1, 3, split_by_any_delimiter),
    b("Splitter.SplitTextByPositions", 1, 2, split_by_positions),
    b("Splitter.SplitTextByLengths", 1, 2, split_by_lengths),
    b("Splitter.SplitByNothing", 0, 0, split_by_nothing),
    b("Combiner.CombineTextByDelimiter", 1, 2, combine_by_delimiter),
    b("Replacer.ReplaceText", 3, 3, replace_text),
    b("Replacer.ReplaceValue", 3, 3, replace_value),
];

fn first_arg(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(arg(a, 0).clone())
}

// ---------------------------------------------------------------------------
// Records.

fn field(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let r = arg(a, 0).clone();
    let name = text(arg(a, 1))?;
    match &r {
        Value::Record(fields) if fields.index(name).is_none() => missing_field(name, &r.unwoven()),
        _ => interp.field(&r, name, false),
    }
}

fn field_or_default(_: &mut Interp, a: &[Value]) -> Res<Value> {
    if arg(a, 0).is_null() {
        return Ok(arg(a, 2).clone());
    }
    let r = record(arg(a, 0))?;
    match r.get(text(arg(a, 1))?) {
        Some(v) => v.clone().check(),
        None => Ok(arg(a, 2).clone()),
    }
}

fn field_names(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let r = record(arg(a, 0))?;
    Ok(Value::list(
        r.names.iter().map(|n| Value::Text(n.clone())).collect(),
    ))
}

fn field_values(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::list(record(arg(a, 0))?.values.to_vec()))
}

fn field_count(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::num(record(arg(a, 0))?.names.len() as f64))
}

fn has_fields(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let r = record(arg(a, 0))?;
    Ok(Value::Logical(
        names(arg(a, 1))?.iter().all(|n| r.index(n).is_some()),
    ))
}

fn fields_of(r: &Record) -> Vec<(Rc<str>, Value)> {
    r.names.iter().cloned().zip(r.values.iter().cloned()).collect()
}

fn add_field(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let r = record(arg(a, 0))?;
    let n = text(arg(a, 1))?;
    if r.index(n).is_some() {
        return name_taken(n);
    }
    let mut f = fields_of(r);
    // a delayed value is a function without parameters, which gives the field's value
    let v = match arg(a, 3) {
        Value::Logical(true) => Value::store(interp.call_whole(&func(arg(a, 2))?.clone(), Vec::new()))?,
        _ => arg(a, 2).clone(),
    };
    f.push((n.into(), v));
    Ok(Value::Record(Rc::new(Record::new(f))))
}

fn missing(v: &Value) -> Res<f64> {
    Ok(opt_number(v)?.unwrap_or(0.0))
}

fn remove_fields(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let r = record(arg(a, 0))?;
    let drop = names(arg(a, 1))?;
    if missing(arg(a, 2))? == 0.0
        && let Some(n) = drop.iter().find(|n| r.index(n).is_none())
    {
        return missing_field(n, &arg(a, 0).unwoven());
    }
    let f = fields_of(r)
        .into_iter()
        .filter(|(n, _)| !drop.contains(n))
        .collect();
    Ok(Value::Record(Rc::new(Record::new(f))))
}

fn rename_fields(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let r = record(arg(a, 0))?;
    let mut f = fields_of(r);
    let mode = missing(arg(a, 2))?;
    for p in super::table::pairs(arg(a, 1))? {
        let old = text(p.first().unwrap_or(&Value::Null))?;
        let new = text(p.get(1).unwrap_or(&Value::Null))?;
        // the names are those of the record given: two fields may exchange theirs
        match r.index(old).and_then(|i| f.get_mut(i)) {
            Some(slot) => slot.0 = new.into(),
            None if mode == 0.0 => {
                return missing_field(old, &arg(a, 0).unwoven());
            }
            None if mode == 2.0 => f.push((new.into(), Value::Null)),
            None => {}
        }
    }
    super::distinct_fields(Record::new(f))
}

fn select_fields(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let r = record(arg(a, 0))?;
    let mode = missing(arg(a, 2))?;
    let mut out = Vec::new();
    for n in names(arg(a, 1))? {
        match r.get(&n) {
            Some(v) => out.push((n, v.clone())),
            None if mode == 2.0 => out.push((n, Value::Null)),
            None if mode == 1.0 => {}
            None => return missing_field(&n, &arg(a, 0).unwoven()),
        }
    }
    Ok(Value::Record(Rc::new(Record::new(out))))
}

fn transform_fields(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let r = record(arg(a, 0))?.clone();
    let mut f = fields_of(&r);
    let mode = missing(arg(a, 2))?;
    for p in super::table::pairs(arg(a, 1))? {
        let n = text(p.first().unwrap_or(&Value::Null))?;
        let fun = func(p.get(1).unwrap_or(&Value::Null))?.clone();
        match f.iter_mut().find(|(m, _)| &**m == n) {
            // a field that is an error stays one, without the others
            Some((_, Value::Error(_))) => {}
            Some(slot) => slot.1 = Value::store(interp.call_whole(&fun, vec![slot.1.clone()]))?,
            None if mode == 2.0 => f.push((n.into(), Value::Null)),
            None if mode == 1.0 => {}
            None => return missing_field(n, &arg(a, 0).unwoven()),
        }
    }
    Ok(Value::Record(Rc::new(Record::new(f))))
}

fn record_combine(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let mut acc = Value::Record(Rc::new(Record::new(Vec::new())));
    for r in items(arg(a, 0))? {
        acc = interp.binary(BinOp::Concat, acc, r)?;
    }
    Ok(acc)
}

fn record_to_table(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let r = record(arg(a, 0))?;
    let rows = r
        .names
        .iter()
        .zip(r.values.iter())
        .map(|(n, v)| vec![Value::Text(n.clone()), v.clone()])
        .collect();
    let cols = vec![
        Column {
            name: "Name".into(),
            ty: MType::prim(Kind::Text),
        },
        Column {
            name: "Value".into(),
            ty: MType::any(),
        },
    ];
    make(interp, cols, rows)
}

fn record_from_list(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let vals = list(arg(a, 0))?.clone();
    let ns = match arg(a, 1) {
        Value::Type(t) => t
            .fields
            .as_ref()
            .map(|f| f.iter().map(|(n, _)| n.clone()).collect())
            .unwrap_or_default(),
        v => names(v)?,
    };
    if ns.len() != vals.len() {
        return expr_err("The number of field names and values must match.");
    }
    super::distinct_fields(Record::new(ns.into_iter().zip(vals.iter().cloned()).collect()))
}

fn record_from_table(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = super::tbl(arg(a, 0))?;
    let (Some(n), Some(v)) = (t.index("Name"), t.index("Value")) else {
        return expr_err("The table must have Name and Value columns.");
    };
    let mut f = Vec::with_capacity(t.rows.len());
    for r in &t.rows {
        let name = text(r.get(n).unwrap_or(&Value::Null))?;
        f.push((Rc::from(name), r.get(v).cloned().unwrap_or(Value::Null)));
    }
    super::distinct_fields(Record::new(f))
}

// ---------------------------------------------------------------------------
// Values.

fn value_is(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::Logical(conforms(arg(a, 0), &mtype(arg(a, 1))?)))
}

fn value_as(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = mtype(arg(a, 1))?;
    if conforms(arg(a, 0), &t) {
        Ok(arg(a, 0).clone())
    } else {
        conv_err(arg(a, 0), super::kind_title(t.kind))
    }
}

/// `Value.ReplaceType`: for tables, the new type's columns rename and retype by position; a record keeps its
/// type with it.
pub(crate) fn replace_type(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = mtype(arg(a, 1).plain())?;
    match (arg(a, 0), &t.fields) {
        // the type a function is given, with the documentation in its metadata, is what `Value.Type`
        // answers; calling it is as before
        (f @ Value::Function(_), _) if t.kind == Kind::Function => {
            interp.describes = true;
            Ok(f.clone().given(arg(a, 1).as_type_part().unwrap_or(t)))
        }
        (Value::Table(tb), Some(f)) if t.kind == Kind::Table => {
            if f.len() != tb.columns.len() {
                return expr_err("The number of columns in the type doesn't match the table.");
            }
            let cols = f
                .iter()
                .map(|(n, ty)| Column {
                    name: n.clone(),
                    ty: ty.clone(),
                })
                .collect();
            let ext = t.ext();
            match super::table::make_rows(interp, cols, tb.rows.clone())? {
                Value::Table(nt) if !ext.keys.is_empty() || ext.partition.is_some() => {
                    let mut nt = Rc::unwrap_or_clone(nt);
                    nt.keys = ext.keys;
                    nt.partition = ext.partition;
                    Ok(Value::table(nt))
                }
                v => Ok(v),
            }
        }
        // (a type of other fields than the record's is not given)
        (Value::Record(r), Some(f)) if t.kind == Kind::Record => {
            let same = f.len() == r.names.len() && f.iter().all(|(n, _)| r.index(n).is_some());
            let mut r = Rc::clone(r);
            if same {
                Rc::make_mut(&mut r).ty = Some(Rc::new(t.clone()));
            }
            Ok(Value::Record(r))
        }
        (v, _) => Ok(v.clone()),
    }
}

/// `Value.Metadata(value)`: a web answer's (`Content.Type`, `Headers`, `Response.Status`); empty
/// for every other value.
fn metadata(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(arg(a, 0).metadata())
}

/// `Value.RemoveMetadata(value, fields)`: without its metadata, or without those fields of it (a
/// name or a list of names; one that is not there is let be).
fn remove_metadata(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let v = arg(a, 0);
    interp.describes = true;
    let kept = match arg(a, 1).plain() {
        Value::Null => Vec::new(),
        fields => {
            let gone = names(fields)?;
            let mut kept = fields_of(record(&v.metadata().woven())?);
            kept.retain(|(n, _)| !gone.contains(n));
            kept
        }
    };
    let kept = Value::Record(Rc::new(Record::new(kept))).gathered();
    Ok(v.clone().with_metadata(kept))
}

fn value_from_text(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let c = culture_arg(interp, arg(a, 1))?;
    let Some(t) = opt_text(arg(a, 0))? else {
        return Ok(arg(a, 0).clone());
    };
    if let Some(n) = convert::number_from_text(t, &c) {
        return Ok(Value::Number(n));
    }
    if let Some(b) = crate::value::parse_bool(t.trim()) {
        return Ok(Value::Logical(b));
    }
    if t.trim().is_empty() {
        return Ok(Value::Null);
    }
    if let Some((ticks, off)) = convert::datetime_from_text(t, &c) {
        return Ok(match off {
            Some(o) => Value::DateTimeZone(ticks, o),
            None if ticks.rem_euclid(crate::m::eval::TICKS_PER_DAY) == 0 && !t.contains(':') => {
                Value::Date(convert::split_ticks(ticks).0)
            }
            None => Value::DateTime(ticks),
        });
    }
    if let Some(ticks) = convert::time_from_text(t, &c) {
        return Ok(Value::Time(ticks));
    }
    if t.contains(':')
        && let Some(ticks) = convert::duration_from_text(t)
    {
        return Ok(Value::Duration(ticks));
    }
    Ok(Value::text(t))
}

/// `Value.Add` and the like: with `Precision.Decimal`, numbers compute as decimals (doubles
/// converted to 15 digits; an overflow gives an infinity, as Desktop does); otherwise the
/// operator.
fn value_arith(interp: &mut Interp, a: &[Value], op: BinOp) -> Res<Value> {
    if let (Value::Number(x), Value::Number(y)) = (arg(a, 0), arg(a, 1))
        && decimal_precision(arg(a, 2))?
    {
        return decimal_op(*x, *y, op);
    }
    interp.binary(op, arg(a, 0).clone(), arg(a, 1).clone())
}

/// One decimal operation on two numbers (see [`value_arith`]).
pub(crate) fn decimal_op(x: Num, y: Num, op: BinOp) -> Res<Value> {
    use crate::m::decimal::DecError;
    let (Some(dx), Some(dy)) = (x.dec(), y.dec()) else {
        return expr_err("The number is out of the range of a decimal.");
    };
    let r = match op {
        BinOp::Add => dx.add(dy),
        BinOp::Sub => dx.sub(dy),
        BinOp::Mul => dx.mul(dy),
        _ => dx.div(dy),
    };
    Ok(match r {
        Ok(d) => Value::dec(d),
        Err(DecError::DivideByZero) => Value::num(dx.to_f64() / 0.0),
        Err(DecError::Overflow) => {
            let positive = match op {
                BinOp::Mul | BinOp::Div => dx.is_negative() == dy.is_negative(),
                BinOp::Sub => !dx.is_negative(),
                _ => !dx.is_negative(),
            };
            Value::num(if positive {
                f64::INFINITY
            } else {
                f64::NEG_INFINITY
            })
        }
    })
}

fn value_add(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    value_arith(interp, a, BinOp::Add)
}

fn value_subtract(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    value_arith(interp, a, BinOp::Sub)
}

fn value_multiply(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    value_arith(interp, a, BinOp::Mul)
}

fn value_divide(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    value_arith(interp, a, BinOp::Div)
}

fn trace(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let v = arg(a, 2).clone();
    // With a delayed value (a function), the trace returns its result.
    if matches!(arg(a, 3), Value::Logical(true)) {
        return interp.call(&v, vec![]);
    }
    Ok(v)
}

fn error_record(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let reason = text(arg(a, 0))?;
    let message = opt_text(arg(a, 1))?.unwrap_or("");
    let parameters = match arg(a, 3) {
        Value::Null => Value::Null,
        v @ Value::List(_) => v.clone(),
        other => return conv_err(other, "List"),
    };
    let code = match opt_text(arg(a, 4))? {
        Some(c) => Value::text(c),
        None => Value::Null,
    };
    Ok(crate::m::eval::error_record(&MError {
        reason: reason.into(),
        message: message.into(),
        detail: arg(a, 2).clone(),
        parameters,
        code,
        view: false,
        described: true,
    }))
}

fn invoke(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let f = func(arg(a, 0))?.clone();
    let args = items(arg(a, 1))?;
    interp.call_whole(&f, args)
}

/// `Expression.Evaluate(document, optional environment)`: the text evaluated with only the
/// environment record's fields in scope (`eval::shared`).
fn evaluate(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let document = text(arg(a, 0))?;
    match arg(a, 1) {
        Value::Null => interp.evaluate_text(document, None),
        env => interp.evaluate_text(document, Some(record(env)?)),
    }
}

fn comparer_from_culture(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(native(Native::Comparer {
        ignore_case: matches!(arg(a, 1), Value::Logical(true)),
        culture: Some(text(arg(a, 0))?.into()),
    }))
}

fn comparer_equals(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let r = interp.call(arg(a, 0), vec![arg(a, 1).clone(), arg(a, 2).clone()])?;
    Ok(Value::Logical(matches!(r, Value::Number(n) if n.f() == 0.0)))
}

// ---------------------------------------------------------------------------
// Binary.

pub(crate) fn binary(v: &Value) -> Res<Rc<Vec<u8>>> {
    match v {
        Value::Binary(b) => b.get(),
        other => conv_err(other, "Binary"),
    }
}

fn b64_val(c: u8) -> Option<u32> {
    Some(u32::from(match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' | b'-' => 62,
        b'/' | b'_' => 63,
        _ => return None,
    }))
}

pub(crate) fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for c in s.bytes() {
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'=' {
            break;
        }
        acc = (acc << 6) | b64_val(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub(crate) fn base64_encode(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for chunk in b.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, x)| acc | (u32::from(*x) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                let idx = ((n >> (18 - 6 * i)) & 63) as usize;
                s.push(char::from(T.get(idx).copied().unwrap_or(b'A')));
            } else {
                s.push('=');
            }
        }
    }
    s
}

pub(crate) fn binary_from_text(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let Some(t) = opt_text(arg(a, 0))? else {
        return Ok(Value::Null);
    };
    interp.tick((t.len() / 64) as u64)?;
    let hex = opt_number(arg(a, 1))? == Some(1.0);
    let bytes = if hex {
        let clean: Vec<u8> = t.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
        if !clean.len().is_multiple_of(2) {
            return err("DataFormat.Error", "The hex text has an odd length.");
        }
        let mut out = Vec::with_capacity(clean.len() / 2);
        for pair in clean.chunks(2) {
            let s = std::str::from_utf8(pair).unwrap_or("");
            match u8::from_str_radix(s, 16) {
                Ok(b) => out.push(b),
                Err(_) => return err("DataFormat.Error", "The text is not valid hex."),
            }
        }
        out
    } else {
        match base64_decode(t) {
            Some(b) => b,
            None => return err("DataFormat.Error", "The text is not valid base64."),
        }
    };
    Ok(Value::bytes(bytes))
}

pub(crate) fn binary_to_text(_: &mut Interp, a: &[Value]) -> Res<Value> {
    if arg(a, 0).is_null() {
        return Ok(Value::Null);
    }
    let b = binary(arg(a, 0))?;
    if opt_number(arg(a, 1))? == Some(1.0) {
        return Ok(Value::text(
            b.iter().map(|x| format!("{x:02x}")).collect::<String>(),
        ));
    }
    Ok(Value::text(base64_encode(&b)))
}

fn binary_from_list(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let mut out = Vec::new();
    for v in items(arg(a, 0))? {
        let n = super::int(&v)?;
        match u8::try_from(n) {
            Ok(b) => out.push(b),
            Err(_) => return expr_err(format!("{n} is not a byte value.")),
        }
    }
    Ok(Value::bytes(out))
}

fn binary_to_list(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::list(
        binary(arg(a, 0))?
            .iter()
            .map(|b| Value::num(f64::from(*b)))
            .collect(),
    ))
}

fn binary_length(_: &mut Interp, a: &[Value]) -> Res<Value> {
    if arg(a, 0).is_null() {
        return Ok(Value::Null);
    }
    // a file not read yet is not read to be measured
    if let Value::Binary(bin) = arg(a, 0)
        && let Some(size) = bin.unread_size()?
    {
        return Ok(Value::num(size as f64));
    }
    Ok(Value::num(binary(arg(a, 0))?.len() as f64))
}

fn binary_buffer(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if let Value::Binary(bin) = arg(a, 0)
        && let Some(large) = bin.buffered()
    {
        return Ok(Value::Binary(Rc::new(large)));
    }
    first_arg(interp, a)
}

fn hash_binary(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    match arg(a, 0) {
        Value::Text(_) => binary_from_text(interp, &[arg(a, 0).clone(), Value::Null]),
        Value::List(_) => binary_from_list(interp, a),
        other => conv_err(other, "List"),
    }
}

fn decompress(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if arg(a, 0).is_null() {
        return Ok(Value::Null);
    }
    let kind = opt_number(arg(a, 1))?.unwrap_or(f64::NAN);
    let max = interp.limits.max_bytes;
    let not_gzip = || err("DataFormat.Error", "The data is not valid gzip.");
    // a file is unpacked as far as it is read (the first rows of a text file)
    let how = match kind {
        0.0 => Some(Packing::Gzip),
        1.0 => Some(Packing::Deflate),
        _ => None,
    };
    if let Some(how) = how
        && let Value::Binary(bin) = arg(a, 0)
        && let Some(file) = bin.origin().and_then(|file| file.unpacked(how, max))
    {
        if how == Packing::Gzip && !crate::gunzip::is_gzip(&bin.head(3)?.0) {
            return not_gzip();
        }
        return Ok(Value::Binary(Rc::new(Bin::file(file))));
    }
    let data = binary(arg(a, 0))?;
    let data: &[u8] = &data;
    if kind == -1.0 {
        return Ok(arg(a, 0).clone());
    }
    let larger = || {
        fatal(crate::Error::LimitExceeded(format!(
            "decompressed data is larger than {max} bytes"
        )))
    };
    let corrupt = || err("DataFormat.Error", "The data could not be decompressed.");
    interp.tick((data.len() / 64) as u64)?;
    if kind == 0.0 {
        if !crate::gunzip::is_gzip(data) {
            return not_gzip();
        }
        let mut out = Vec::new();
        let most = (max as u64).saturating_add(1);
        let read = crate::gunzip::Gunzip::new(data).and_then(|g| g.take(most).read_to_end(&mut out));
        return match read {
            Ok(_) if out.len() > max => larger(),
            Ok(_) => Ok(Value::bytes(out)),
            Err(_) => corrupt(),
        };
    }
    if kind != 1.0 {
        return unsupported("a `Binary.Decompress` compression other than Deflate or GZip");
    }
    match miniz_oxide::inflate::decompress_to_vec_with_limit(data, max) {
        Ok(v) => Ok(Value::bytes(v)),
        Err(e) if matches!(e.status, miniz_oxide::inflate::TINFLStatus::HasMoreOutput) => larger(),
        Err(_) => corrupt(),
    }
}

/// Decodes bytes with a code page (65001 UTF-8, 1200/1201 UTF-16, 1252, 28591, 20127 and the
/// other single-byte ones of [`crate::codepage`]);
/// a BOM wins over the code page.
pub(crate) fn decode(bytes: &[u8], code_page: Option<f64>) -> Res<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Ok(utf8(rest));
    }
    let utf16 = |b: &[u8], le: bool| -> String {
        let units: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                if le {
                    u16::from_le_bytes(*pair)
                } else {
                    u16::from_be_bytes(*pair)
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return Ok(utf16(rest, true));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return Ok(utf16(rest, false));
    }
    let page = code_page.map(|c| c as i64);
    if let Some(text) = decode_part(bytes, page) {
        return Ok(text);
    }
    match page {
        Some(1200) => Ok(utf16(bytes, true)),
        Some(1201) => Ok(utf16(bytes, false)),
        other => unsupported(format!("text encoding (code page) {}", other.unwrap_or_default())),
    }
}

/// The text of part of a file in a code page where a line break is one byte and every byte (or
/// UTF-8 sequence) means the same wherever it is: the parts between line breaks, end to end, are
/// [`decode`]'s text after the byte order mark. `None` for another code page.
pub(crate) fn decode_part(bytes: &[u8], page: Option<i64>) -> Option<String> {
    Some(match page {
        None | Some(65001) => utf8(bytes),
        Some(1252) => bytes.iter().map(|&b| cp1252(b)).collect(),
        Some(28591) => bytes.iter().map(|&b| char::from(b)).collect(),
        Some(20127) => bytes
            .iter()
            .map(|&b| if b < 128 { char::from(b) } else { '?' })
            .collect(),
        Some(page) => return crate::codepage::decode(bytes, page),
    })
}

/// UTF-8 text, a replacement character in place of what is not (checked first whether it all is:
/// several times faster).
fn utf8(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(t) => t.to_string(),
        Err(_) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn cp1252(b: u8) -> char {
    const HIGH: [u16; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152,
        0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122,
        0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
    ];
    if (0x80..0xA0).contains(&b) {
        HIGH.get(usize::from(b - 0x80))
            .and_then(|&u| char::from_u32(u32::from(u)))
            .unwrap_or('?')
    } else {
        char::from(b)
    }
}

fn text_from_binary(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    match arg(a, 0) {
        Value::Null => Ok(Value::Null),
        v => {
            let b = binary(v)?;
            let s = decode(&b, opt_number(arg(a, 1))?)?;
            interp.check_text(s.len())?;
            Ok(Value::text(s))
        }
    }
}

/// `Text.ToBinary(text, encoding, includeByteOrderMark)`: a character a single-byte code page
/// lacks is `?`. The Unicode encodings have a byte order mark, the others none.
pub(crate) fn text_to_binary(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let Some(t) = opt_text(arg(a, 0))? else {
        return Ok(Value::Null);
    };
    interp.tick(t.len() as u64)?;
    let page = opt_number(arg(a, 1))?.map_or(65001, |c| c as i64);
    let mark =
        |bom: &'static [u8]| -> Res<Vec<u8>> { Ok(if opt_bool(arg(a, 2))? { bom } else { &[] }.to_vec()) };
    let bytes = match page {
        65001 => [mark(&[0xEF, 0xBB, 0xBF])?, t.as_bytes().to_vec()].concat(),
        1200 => {
            let mut out = mark(&[0xFF, 0xFE])?;
            out.extend(t.encode_utf16().flat_map(u16::to_le_bytes));
            out
        }
        1201 => {
            let mut out = mark(&[0xFE, 0xFF])?;
            out.extend(t.encode_utf16().flat_map(u16::to_be_bytes));
            out
        }
        page => {
            // every character of the page, decoded once
            let mut high = std::collections::HashMap::new();
            for b in 0x80..=0xFFu8 {
                let Some(s) = decode_part(&[b], Some(page)) else {
                    return unsupported(format!("text encoding (code page) {page}"));
                };
                if let Some(c) = s.chars().next().filter(|c| !matches!(c, '?' | '\u{FFFD}')) {
                    high.entry(c).or_insert(b);
                }
            }
            t.chars()
                .map(|c| match u8::try_from(c) {
                    Ok(b) if b < 0x80 => b,
                    _ => high.get(&c).copied().unwrap_or(b'?'),
                })
                .collect()
        }
    };
    Ok(Value::bytes(bytes))
}

/// How `Lines.FromText` and `Lines.FromBinary` cut a text.
struct LineOptions {
    /// A line break between quotes does not end the line.
    quoted: bool,
    /// The delimiter a quote must follow, or start the line, to count; `None`: anywhere.
    after: Option<char>,
    /// The line breaks stay at the end of their lines.
    separators: bool,
    encoding: Option<f64>,
}

/// The options from `quoteStyle` (a `QuoteStyle`, or a record of every option), then
/// `includeLineSeparators`. Quotes count anywhere unless `CsvStyle.QuoteAfterDelimiter` says
/// otherwise, and a `CsvStyle` alone means `QuoteStyle.Csv`.
fn line_options(style: &Value, separators: &Value) -> Res<LineOptions> {
    let Value::Record(r) = style else {
        return Ok(LineOptions {
            quoted: opt_number(style)? == Some(1.0),
            after: None,
            separators: opt_bool(separators)?,
            encoding: None,
        });
    };
    if !separators.is_null() {
        return expr_err("The options record cannot be used with includeLineSeparators.");
    }
    let get = |n: &str| r.get(n).unwrap_or(&Value::Null);
    let csv_style = opt_number(get("CsvStyle"))?;
    let delimiter = match opt_text(get("Delimiter"))? {
        None => ',',
        Some(d) => {
            let mut it = d.chars();
            match (it.next(), it.next()) {
                (Some(c), None) => c,
                _ => return expr_err("The Delimiter must be a single character."),
            }
        }
    };
    Ok(LineOptions {
        quoted: opt_number(get("QuoteStyle"))?.map_or(csv_style.is_some(), |q| q == 1.0),
        after: (csv_style == Some(0.0)).then_some(delimiter),
        separators: opt_bool(get("IncludeLineSeparators"))?,
        encoding: opt_number(get("Encoding"))?,
    })
}

fn split_lines(t: &str, o: &LineOptions) -> Vec<Value> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' && o.quoted {
            // a doubled quote closes and opens again, which changes nothing
            in_quotes = !in_quotes && o.after.is_none_or(|d| cur.is_empty() || cur.ends_with(d));
        }
        if in_quotes || !matches!(c, '\r' | '\n') {
            cur.push(c);
            continue;
        }
        let pair = c == '\r' && chars.next_if_eq(&'\n').is_some();
        if o.separators {
            cur.push(c);
            cur.extend(pair.then_some('\n'));
        }
        out.push(Value::text(std::mem::take(&mut cur)));
    }
    if !cur.is_empty() {
        out.push(Value::text(cur));
    }
    out
}

fn lines_from_text(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let o = line_options(arg(a, 1), arg(a, 2))?;
    Ok(Value::list(split_lines(text(arg(a, 0))?, &o)))
}

fn lines_from_binary(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let o = line_options(arg(a, 1), arg(a, 2))?;
    let encoding = opt_number(arg(a, 3))?.or(o.encoding);
    let s = decode(&binary(arg(a, 0))?, encoding)?;
    Ok(Value::list(split_lines(&s, &o)))
}

fn lines_to_text(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let sep = opt_text(arg(a, 1))?.unwrap_or("\r\n");
    let mut out = String::new();
    for l in items(arg(a, 0))? {
        out.push_str(text(&l)?);
        out.push_str(sep);
    }
    Ok(Value::text(out))
}

// ---------------------------------------------------------------------------
// Splitters, combiners, replacers.

pub(crate) fn quote_csv(v: &Value) -> Res<bool> {
    Ok(opt_number(v)?.unwrap_or(1.0) == 1.0)
}

fn split_by_delimiter(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let d = text(arg(a, 0))?;
    let always = match opt_number(arg(a, 2))? {
        None => false,
        Some(n) if n == 0.0 || n == 1.0 => n == 1.0,
        Some(n) => return expr_err(format!("The value {n} is not a CsvStyle.")),
    };
    Ok(native(Native::SplitByDelimiter(
        d.into(),
        quote_csv(arg(a, 1))?,
        always,
    )))
}

fn split_by_any_delimiter(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let ds = names(arg(a, 0))?;
    Ok(native(Native::SplitByAnyDelimiter(
        Rc::new(ds),
        quote_csv(arg(a, 1))?,
        opt_bool(arg(a, 2))?,
    )))
}

pub(super) fn positions(v: &Value) -> Res<Vec<usize>> {
    items(v)?.iter().map(count).collect()
}

fn split_by_positions(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(native(Native::SplitByPositions(
        Rc::new(positions(arg(a, 0))?),
        opt_bool(arg(a, 1))?,
    )))
}

fn split_by_lengths(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(native(Native::SplitByLengths(
        Rc::new(positions(arg(a, 0))?),
        opt_bool(arg(a, 1))?,
    )))
}

fn split_by_nothing(_: &mut Interp, _: &[Value]) -> Res<Value> {
    Ok(native(Native::SplitByNothing))
}

fn combine_by_delimiter(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(native(Native::CombineByDelimiter(
        text(arg(a, 0))?.into(),
        super::extra::quote_style(arg(a, 1))?,
    )))
}

fn replace_text(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    match arg(a, 0) {
        Value::Null => Ok(Value::Null),
        Value::Text(t) => {
            let old = text(arg(a, 1))?;
            let new = text(arg(a, 2))?;
            super::text::replace_text(interp, t, old, new)
        }
        other => conv_err(other, "Text"),
    }
}

fn replace_value(_: &mut Interp, a: &[Value]) -> Res<Value> {
    if values_equal(arg(a, 0), arg(a, 1)) {
        Ok(arg(a, 2).clone())
    } else {
        Ok(arg(a, 0).clone())
    }
}

/// Splits on any of `delims`; with `csv`, a field starting with `"` runs to its
/// closing quote (`""` is a quote). With `always` too, a quote anywhere in a field opens a
/// quoted part, not only at its start.
pub(crate) fn split_text(t: &str, delims: &[&str], csv: bool, always: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut rest = t;
    let mut at_field_start = true;
    while !rest.is_empty() {
        if csv && (at_field_start || always) && rest.starts_with('"') {
            let mut body = rest.get(1..).unwrap_or("");
            loop {
                match body.find('"') {
                    None => {
                        cur.push_str(body);
                        body = "";
                        break;
                    }
                    Some(i) => {
                        cur.push_str(body.get(..i).unwrap_or(""));
                        let after = body.get(i + 1..).unwrap_or("");
                        if let Some(r) = after.strip_prefix('"') {
                            cur.push('"');
                            body = r;
                        } else {
                            body = after;
                            break;
                        }
                    }
                }
            }
            rest = body;
            at_field_start = false;
            continue;
        }
        if let Some(d) = delims.iter().find(|d| !d.is_empty() && rest.starts_with(**d)) {
            out.push(std::mem::take(&mut cur));
            rest = rest.get(d.len()..).unwrap_or("");
            at_field_start = true;
            continue;
        }
        let mut chars = rest.chars();
        if let Some(c) = chars.next() {
            cur.push(c);
        }
        rest = chars.as_str();
        at_field_start = false;
    }
    out.push(cur);
    out
}

pub(crate) fn call_native(interp: &mut Interp, n: &Native, args: Vec<Value>) -> Res<Value> {
    match n {
        Native::Typed(t, f) => return super::types::call_typed(interp, t, f, args),
        Native::BinaryFormat(fmt) => return super::binfmt::call(interp, fmt, &args),
        Native::CubeMeasure(c) => return super::cube::call_measure(interp, c, &args),
        Native::ScalarVector(t, f) => return super::host::call_scalar_vector(interp, t, f, args),
        Native::Remote(f) => return crate::m::remote::call_function(interp, f, args),
        _ => {}
    }
    let mut args = args.into_iter();
    let x = args.next().unwrap_or(Value::Null);
    match n {
        Native::Comparer { ignore_case, culture } => {
            // (x, y) → -1, 0 or 1: the ordinal comparers compare texts by their UTF-16 code
            // units, a culture's by its linguistic order
            let y = args.next().unwrap_or(Value::Null);
            let order = match (culture, &x, &y) {
                (Some(c), Value::Text(x), Value::Text(y)) => culture_order(c, x, y, *ignore_case),
                _ => crate::m::eval::compare_values(&x, &y, *ignore_case),
            };
            Ok(Value::num(match order {
                std::cmp::Ordering::Less => -1.0,
                std::cmp::Ordering::Equal => 0.0,
                std::cmp::Ordering::Greater => 1.0,
            }))
        }
        Native::SplitByNothing => Ok(Value::list(vec![x])),
        Native::CombineByDelimiter(..) | Native::CombineByEachDelimiter(..) | Native::CombineByRanges(..) => {
            super::extra::call_combiner(interp, n, &x)
        }
        _ => {
            let Value::Text(t) = &x else {
                return match x {
                    Value::Null => Ok(Value::list(vec![Value::Null])),
                    other => conv_err(&other, "Text"),
                };
            };
            let parts: Vec<String> = match (Split::of(n), n) {
                (Some(by), _) => {
                    interp.tick(by.steps(t))?;
                    by.parts(t)
                }
                (None, Native::SplitByTransition(tests)) => split_at_transitions(interp, tests, t)?,
                _ => vec![t.to_string()],
            };
            interp.check_rows(parts.len())?;
            interp.tick(parts.len() as u64)?;
            Ok(Value::list(parts.into_iter().map(Value::text).collect()))
        }
    }
}

/// Two texts in the linguistic order of a culture; texts that differ only by case are equal, or the
/// lower-case letter comes first, as the reference page of `Comparer.FromCulture` shows.
fn culture_order(culture: &str, x: &str, y: &str, ignore_case: bool) -> std::cmp::Ordering {
    let order = bicraft_locale::collation::TextOrder::for_culture(Some(culture)).compare_without_case(x, y);
    if ignore_case || order.is_ne() {
        return order;
    }
    let differing = x.chars().zip(y.chars()).find(|(p, q)| p != q);
    match differing {
        Some((p, q)) if p.is_lowercase() != q.is_lowercase() => q.is_lowercase().cmp(&p.is_lowercase()),
        _ => x.cmp(y),
    }
}

/// A splitter of texts that any thread may run.
pub(super) struct Split<'n> {
    by: By<'n>,
    /// From the end of the text.
    end: bool,
}

enum By<'n> {
    /// The delimiters, and whether quotes are read and open a part anywhere ([`split_text`]).
    Delimiters(Vec<&'n str>, bool, bool),
    Positions(&'n [usize]),
    Lengths(&'n [usize]),
    /// The delimiters as the text is read (from its end, each is reversed), whether quotes are read,
    /// and whether each serves once, in order ([`split_quoted`]).
    Quoted(Vec<String>, bool, bool),
    Ranges(&'n [(usize, usize)]),
    RepeatedLengths(usize),
    Whitespace(bool),
    /// Between a character of the first and one of the second.
    Transition(&'n [char], &'n [char]),
}

impl<'n> Split<'n> {
    /// `None`: no splitter, or one that calls functions.
    pub fn of(n: &'n Native) -> Option<Self> {
        let from = |end: bool, ds: &[Rc<str>]| -> Vec<String> {
            let one = |d: &Rc<str>| if end { rev(d) } else { d.to_string() };
            ds.iter().map(one).collect()
        };
        let (by, end) = match n {
            Native::SplitByDelimiter(d, csv, always) => (By::Delimiters(vec![d], *csv, *always), false),
            Native::SplitByAnyDelimiter(ds, csv, false) => (
                By::Delimiters(ds.iter().map(|d| &**d).collect(), *csv, false),
                false,
            ),
            Native::SplitByAnyDelimiter(ds, csv, true) => (By::Quoted(from(true, ds), *csv, false), true),
            Native::SplitByEachDelimiter(ds, csv, end) => (By::Quoted(from(*end, ds), *csv, true), *end),
            Native::SplitByPositions(ps, end) => (By::Positions(ps), *end),
            Native::SplitByLengths(ls, end) => (By::Lengths(ls), *end),
            Native::SplitByRanges(ranges, end) => (By::Ranges(ranges), *end),
            Native::SplitByRepeatedLengths(len, end) => (By::RepeatedLengths(*len), *end),
            Native::SplitByWhitespace(csv) => (By::Whitespace(*csv), false),
            Native::SplitByTransition(tests) => match &**tests {
                (CharTest::Chars(before), CharTest::Chars(after)) => (By::Transition(before, after), false),
                _ => return None,
            },
            _ => return None,
        };
        Some(Self { by, end })
    }

    /// The steps counted for splitting `t`, beside its parts.
    pub fn steps(&self, t: &str) -> u64 {
        let read = splitter_steps(t);
        match &self.by {
            By::Delimiters(..) => 0,
            By::Positions(_) | By::Lengths(_) if !self.end => 0,
            By::Transition(..) => read.saturating_add(t.chars().count() as u64),
            _ => read,
        }
    }

    pub fn parts(&self, t: &str) -> Vec<String> {
        if !self.end {
            return self.forward(t);
        }
        // the reversed text split, the parts reversed back
        let mut parts: Vec<String> = self.forward(&rev(t)).iter().map(|p| rev(p)).collect();
        parts.reverse();
        parts
    }

    fn forward(&self, t: &str) -> Vec<String> {
        use super::text::{place, slice};
        match &self.by {
            By::Delimiters(ds, csv, always) => split_text(t, ds, *csv, *always),
            By::Positions(ps) => {
                let one = |(i, &p): (usize, &usize)| {
                    let end = ps.get(i.saturating_add(1)).copied().unwrap_or(usize::MAX);
                    slice(t, p, end.saturating_sub(p)).to_string()
                };
                ps.iter().enumerate().map(one).collect()
            }
            By::Lengths(ls) => {
                let mut rest = t;
                let one = |&l: &usize| {
                    let (part, after) = rest.split_at(place(rest, l));
                    rest = after;
                    part.to_string()
                };
                ls.iter().map(one).collect()
            }
            By::Quoted(ds, csv, each) => split_quoted(t, ds, *csv, *each),
            By::Ranges(ranges) => {
                let one = |&(offset, count): &(usize, usize)| slice(t, offset, count).to_string();
                ranges.iter().map(one).collect()
            }
            By::RepeatedLengths(len) => {
                let mut parts = Vec::new();
                let mut rest = t;
                while !rest.is_empty() {
                    let (part, after) = rest.split_at(place(rest, (*len).max(1)));
                    parts.push(part.to_string());
                    rest = after;
                }
                parts
            }
            By::Whitespace(csv) => split_whitespace(t, *csv),
            By::Transition(before, after) => {
                let mut parts = Vec::new();
                let mut part = String::new();
                let mut previous = None;
                for c in t.chars() {
                    if previous.is_some_and(|p| before.contains(&p)) && after.contains(&c) {
                        parts.push(std::mem::take(&mut part));
                    }
                    part.push(c);
                    previous = Some(c);
                }
                parts.push(part);
                parts
            }
        }
    }
}
