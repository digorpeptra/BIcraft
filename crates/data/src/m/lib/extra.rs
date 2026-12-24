//! Library functions of G108: hyperbolic and counting `Number.*` functions, the positional and
//! sequence `Combiner.*` functions, `List.FindText`, `Duration.ToRecord`, the file-time readers,
//! `Uri.EscapeDataString`, `Uri.BuildQueryString` and `Guid.From`. Their behaviour is noted in our
//! own words in docs/formats/data-sources.md, "Added in G108".

use std::fmt::Write as _;
use std::rc::Rc;

use super::datetime::clock;
use super::{Builtin, arg, b, conv_err, count, items, list, native, opt_number, opt_text, record, text};
use crate::m::eval::{Interp, TICKS_PER_DAY, TICKS_PER_HOUR, TICKS_PER_MINUTE, TICKS_PER_SECOND, in_range};
use crate::m::value::{Native, Num, Res, Value, expr_err};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Number.Atan2", 2, 2, atan2),
    b("Number.Sinh", 1, 1, sinh),
    b("Number.Cosh", 1, 1, cosh),
    b("Number.Tanh", 1, 1, tanh),
    b("Number.Combinations", 2, 2, combinations),
    b("Number.Permutations", 2, 2, permutations),
    b(
        "Combiner.CombineTextByEachDelimiter",
        1,
        2,
        combine_by_each_delimiter,
    ),
    b("Combiner.CombineTextByLengths", 1, 2, combine_by_lengths),
    b("Combiner.CombineTextByPositions", 1, 2, combine_by_positions),
    b("Combiner.CombineTextByRanges", 1, 2, combine_by_ranges),
    b("List.FindText", 2, 2, find_text),
    b("Duration.ToRecord", 1, 1, duration_to_record),
    b("DateTime.FromFileTime", 1, 1, datetime_from_file_time),
    b("DateTimeZone.FromFileTime", 1, 1, datetimezone_from_file_time),
    b("Uri.EscapeDataString", 1, 1, escape_data_string),
    b("Uri.BuildQueryString", 1, 1, build_query_string),
    b("Guid.From", 1, 1, guid_from),
];

// ---------------------------------------------------------------------------
// Numbers.

fn unary(a: &[Value], f: fn(f64) -> f64) -> Res<Value> {
    Ok(match opt_number(arg(a, 0))? {
        None => Value::Null,
        Some(n) => Value::num(f(n)),
    })
}

fn sinh(_: &mut Interp, a: &[Value]) -> Res<Value> {
    unary(a, f64::sinh)
}

fn cosh(_: &mut Interp, a: &[Value]) -> Res<Value> {
    unary(a, f64::cosh)
}

fn tanh(_: &mut Interp, a: &[Value]) -> Res<Value> {
    unary(a, f64::tanh)
}

/// The angle of the point (x, y) from the x axis, in radians (`y` comes first).
fn atan2(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match (opt_number(arg(a, 0))?, opt_number(arg(a, 1))?) {
        (Some(y), Some(x)) => Ok(Value::num(y.atan2(x))),
        _ => Ok(Value::Null),
    }
}

/// Two whole non-negative counts, or `None` when either is null.
fn counts(a: &[Value]) -> Res<Option<(f64, f64)>> {
    let (Some(n), Some(k)) = (opt_number(arg(a, 0))?, opt_number(arg(a, 1))?) else {
        return Ok(None);
    };
    for x in [n, k] {
        if !(x.is_finite() && x.fract() == 0.0 && x >= 0.0) {
            return expr_err(format!("The count {x} must be a non-negative whole number."));
        }
    }
    Ok(Some((n, k)))
}

/// The product (n - k + 1) × … × n divided term by term by 1 × … × k when `choose`; stops once the
/// value overflows to infinity, so a huge count costs no more than the double can hold.
fn falling(n: f64, k: f64, choose: bool) -> f64 {
    let mut r = 1.0_f64;
    let mut i = 1.0_f64;
    while i <= k && r.is_finite() {
        r *= n - k + i;
        if choose {
            r /= i;
        }
        i += 1.0;
    }
    r.round()
}

/// How many ways to choose `combinationSize` items out of `setSize`, order not counting.
fn combinations(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(match counts(a)? {
        None => Value::Null,
        Some((n, k)) if k > n => Value::num(0.0),
        Some((n, k)) => Value::num(falling(n, k.min(n - k), true)),
    })
}

/// How many ordered arrangements of `permutationSize` items out of `setSize`.
fn permutations(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(match counts(a)? {
        None => Value::Null,
        Some((n, k)) if k > n => Value::num(0.0),
        Some((n, k)) => Value::num(falling(n, k, false)),
    })
}

// ---------------------------------------------------------------------------
// Combiners.

/// A quote style argument: `true` for `QuoteStyle.Csv`; null or `QuoteStyle.None` is `false`.
pub(crate) fn quote_style(v: &Value) -> Res<bool> {
    match opt_number(v)? {
        None => Ok(false),
        Some(n) if n == 0.0 || n == 1.0 => Ok(n == 1.0),
        Some(n) => expr_err(format!("The value {n} is not a QuoteStyle.")),
    }
}

fn combine_by_each_delimiter(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let ds = items(arg(a, 0))?
        .iter()
        .map(|d| text(d).map(Rc::from))
        .collect::<Res<Vec<Rc<str>>>>()?;
    Ok(native(Native::CombineByEachDelimiter(
        Rc::new(ds),
        quote_style(arg(a, 1))?,
    )))
}

fn template(v: &Value) -> Res<Rc<str>> {
    Ok(Rc::from(opt_text(v)?.unwrap_or("")))
}

fn opt_count(v: &Value) -> Res<Option<usize>> {
    match v {
        Value::Null => Ok(None),
        other => count(other).map(Some),
    }
}

/// Each text written at its offset, truncated to its length (or whole when the length is null).
fn combine_by_ranges(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let ranges = items(arg(a, 0))?
        .iter()
        .map(|r| {
            let pair = items(r)?;
            match pair.as_slice() {
                [o, l] => Ok((count(o)?, opt_count(l)?)),
                _ => expr_err("A range must be a list of an offset and a length."),
            }
        })
        .collect::<Res<Vec<_>>>()?;
    Ok(native(Native::CombineByRanges(
        Rc::new(ranges),
        template(arg(a, 1))?,
    )))
}

/// Each text cut to its length, the pieces end to end.
fn combine_by_lengths(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let mut at = 0usize;
    let mut ranges = Vec::new();
    for l in items(arg(a, 0))?.iter() {
        let l = count(l)?;
        ranges.push((at, Some(l)));
        at = at.saturating_add(l);
    }
    Ok(native(Native::CombineByRanges(
        Rc::new(ranges),
        template(arg(a, 1))?,
    )))
}

/// Each text starting at its position and cut where the next one starts; the last one whole.
fn combine_by_positions(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let ps = items(arg(a, 0))?.iter().map(count).collect::<Res<Vec<usize>>>()?;
    let ranges = ps
        .iter()
        .enumerate()
        .map(|(i, &p)| (p, ps.get(i + 1).map(|&next| next.saturating_sub(p))))
        .collect();
    Ok(native(Native::CombineByRanges(
        Rc::new(ranges),
        template(arg(a, 1))?,
    )))
}

/// A text quoted the CSV way when it holds one of `delims` or a quote.
pub(super) fn quoted(t: &str, delims: &[&str]) -> String {
    if t.contains('"') || delims.iter().any(|d| !d.is_empty() && t.contains(d)) {
        format!("\"{}\"", t.replace('"', "\"\""))
    } else {
        t.to_string()
    }
}

/// The texts of a combiner's input list; null items are empty.
fn texts(v: &Value) -> Res<Vec<Rc<str>>> {
    items(v)?
        .iter()
        .map(|x| match x {
            Value::Null => Ok(Rc::from("")),
            Value::Text(t) => Ok(t.clone()),
            other => conv_err(other, "Text"),
        })
        .collect()
}

/// Runs a combiner returned by `Combiner.*` on a list of texts.
pub(crate) fn call_combiner(interp: &mut Interp, n: &Native, x: &Value) -> Res<Value> {
    let ts = texts(x)?;
    interp.tick(ts.len() as u64)?;
    let mut out = String::new();
    match n {
        Native::CombineByDelimiter(d, csv) => {
            for (i, t) in ts.iter().enumerate() {
                if i > 0 {
                    out.push_str(d);
                }
                if *csv {
                    out.push_str(&quoted(t, &[d]));
                } else {
                    out.push_str(t);
                }
                interp.check_text(out.len())?;
            }
        }
        Native::CombineByEachDelimiter(ds, csv) => {
            let all: Vec<&str> = ds.iter().map(|d| &**d).collect();
            for (i, t) in ts.iter().enumerate() {
                if i > 0 {
                    match ds.get(i - 1) {
                        Some(d) => out.push_str(d),
                        None => {
                            return expr_err(format!(
                                "{} texts need {} delimiters, but {} were given.",
                                ts.len(),
                                ts.len() - 1,
                                ds.len()
                            ));
                        }
                    }
                }
                if *csv {
                    out.push_str(&quoted(t, &all));
                } else {
                    out.push_str(t);
                }
                interp.check_text(out.len())?;
            }
        }
        Native::CombineByRanges(ranges, template) => {
            let mut canvas: Vec<char> = template.chars().collect();
            for ((offset, len), t) in ranges.iter().zip(ts.iter()) {
                let piece: Vec<char> = match len {
                    Some(l) => t.chars().take(*l).collect(),
                    None => t.chars().collect(),
                };
                let end = offset.saturating_add(piece.len());
                interp.check_text(end)?;
                if canvas.len() < end {
                    canvas.resize(end, ' ');
                }
                for (slot, c) in canvas.iter_mut().skip(*offset).zip(piece) {
                    *slot = c;
                }
            }
            out = canvas.into_iter().collect();
        }
        _ => return expr_err("This function is not a combiner."),
    }
    Ok(Value::text(out))
}

// ---------------------------------------------------------------------------
// Lists, durations, file times.

/// The text items of the list that contain the text (ordinal, case-sensitive).
fn find_text(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = list(arg(a, 0))?.clone();
    let needle = text(arg(a, 1))?;
    interp.tick(l.len() as u64)?;
    let mut out = Vec::new();
    for x in l.iter() {
        if let Value::Text(t) = x.clone().check()?
            && t.contains(needle)
        {
            out.push(Value::Text(t));
        }
    }
    Ok(Value::list(out))
}

fn duration_to_record(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match arg(a, 0) {
        Value::Duration(t) => Ok(Value::record(vec![
            ("Days", Value::num((t / TICKS_PER_DAY) as f64)),
            ("Hours", Value::num((t % TICKS_PER_DAY / TICKS_PER_HOUR) as f64)),
            (
                "Minutes",
                Value::num((t % TICKS_PER_HOUR / TICKS_PER_MINUTE) as f64),
            ),
            (
                "Seconds",
                Value::num((t % TICKS_PER_MINUTE) as f64 / TICKS_PER_SECOND as f64),
            ),
        ])),
        other => conv_err(other, "Duration"),
    }
}

/// Days from 1601-01-01 (the file-time epoch) to 1899-12-30 (the serial epoch).
const FILE_TIME_EPOCH_DAYS: i64 = 109_205;

/// A Windows file time (100-nanosecond ticks since 1601-01-01 UTC) as local ticks since
/// 1899-12-30, with the local offset; `None` for null.
fn file_time(interp: &mut Interp, v: &Value) -> Res<Option<(i64, i32)>> {
    let Some(given) = opt_number(v)? else {
        return Ok(None);
    };
    if !(given.is_finite() && given.fract() == 0.0 && (0.0..9.0e18).contains(&given)) {
        return expr_err(format!(
            "The file time {given} must be a non-negative whole number."
        ));
    }
    // a file time of today has more digits than a double
    let exact = match v {
        Value::Number(Num::D(d)) => d.to_i128().and_then(|t| i64::try_from(t).ok()),
        _ => None,
    };
    let ticks = exact.unwrap_or(given as i64);
    let (Some(offset), Some(_)) = (interp.clock_local_offset_minutes(), interp.clock_utc_ms()) else {
        return clock(interp, &[]).map(|_| None);
    };
    let local = ticks
        .saturating_sub(FILE_TIME_EPOCH_DAYS * TICKS_PER_DAY)
        .saturating_add(i64::from(offset).saturating_mul(TICKS_PER_MINUTE));
    Ok(Some((local, offset)))
}

fn datetime_from_file_time(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    match file_time(interp, arg(a, 0))? {
        None => Ok(Value::Null),
        Some((t, _)) => in_range(Value::DateTime(t)),
    }
}

fn datetimezone_from_file_time(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    match file_time(interp, arg(a, 0))? {
        None => Ok(Value::Null),
        Some((t, offset)) => in_range(Value::DateTimeZone(t, offset)),
    }
}

// ---------------------------------------------------------------------------
// URIs and GUIDs.

/// Percent-encodes every UTF-8 byte except the unreserved characters of RFC 3986
/// (letters, digits, `-`, `.`, `_`, `~`).
fn escape(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    for byte in t.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn escape_data_string(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = text(arg(a, 0))?;
    interp.check_text(t.len().saturating_mul(3))?;
    Ok(Value::text(escape(t)))
}

/// `name=value` pairs joined by `&`, both escaped; a list value repeats its name.
fn build_query_string(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let r = record(arg(a, 0))?;
    let mut parts = Vec::new();
    for (name, v) in r.names.iter().zip(r.values.iter()) {
        let values = match v.clone().check()? {
            Value::List(l) => l.iter().map(|x| x.clone().check()).collect::<Res<Vec<_>>>()?,
            one => vec![one],
        };
        for x in values {
            parts.push(format!("{}={}", escape(name), escape(text(&x)?)));
        }
    }
    let out = parts.join("&");
    interp.check_text(out.len())?;
    Ok(Value::text(out))
}

/// A GUID written as 32 hex digits, alone or 8-4-4-4-12 with hyphens, optionally in braces or
/// parentheses, as lower-case 8-4-4-4-12 text.
fn guid_from(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let Some(t) = opt_text(arg(a, 0))? else {
        return Ok(Value::Null);
    };
    let inner = t
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .or_else(|| t.strip_prefix('(').and_then(|s| s.strip_suffix(')')))
        .unwrap_or(t);
    let groups: Vec<&str> = inner.split('-').collect();
    let shape_ok = match groups.as_slice() {
        [one] => one.len() == 32,
        [a1, a2, a3, a4, a5] => [a1.len(), a2.len(), a3.len(), a4.len(), a5.len()] == [8, 4, 4, 4, 12],
        _ => false,
    };
    let hex: String = groups.concat();
    if !shape_ok || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return expr_err(format!(
            "The value \"{}\" isn't a GUID.",
            crate::value::truncate(t)
        ));
    }
    let h = hex.to_ascii_lowercase();
    let part = |r: std::ops::Range<usize>| h.get(r).unwrap_or("");
    Ok(Value::text(format!(
        "{}-{}-{}-{}-{}",
        part(0..8),
        part(8..12),
        part(12..16),
        part(16..20),
        part(20..32)
    )))
}
