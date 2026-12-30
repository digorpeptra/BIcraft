//! `List.*`.

use crate::m::described::Meta;
use std::rc::Rc;

use super::criteria::{Comparison, Equation};
use super::{
    Builtin, arg, b, conv_err, count, decimal_precision, func, items, list, number, opt_number, out_of_range,
    position,
};
use crate::m::ast::BinOp;
use crate::m::eval::{Interp, TICKS_PER_DAY, TICKS_PER_MINUTE, compare_values, in_range, values_equal};
use crate::m::value::{Func, Kind, Native, Num, Res, Value, Values, expr_err, fatal, not_enough, too_many};

pub(crate) static FUNCS: &[Builtin] = &[
    b("List.Count", 1, 1, count_fn),
    b("List.NonNullCount", 1, 1, non_null_count),
    b("List.IsEmpty", 1, 1, is_empty),
    b("List.Sum", 1, 2, sum),
    b("List.Product", 1, 2, product),
    b("List.Average", 1, 2, average),
    b("List.Min", 1, 4, min).with(Meta::First(&[1])),
    b("List.Max", 1, 4, max).with(Meta::First(&[1])),
    b("List.Median", 1, 2, median),
    b("List.First", 1, 2, first).with(Meta::Items(&[1])),
    b("List.Last", 1, 2, last).with(Meta::Items(&[1])),
    b("List.FirstN", 2, 2, first_n).with(Meta::Items(&[])),
    b("List.LastN", 1, 2, last_n).with(Meta::Items(&[])),
    b("List.Skip", 1, 2, skip).with(Meta::Items(&[])),
    b("List.RemoveFirstN", 1, 2, skip).with(Meta::Items(&[])),
    b("List.RemoveLastN", 1, 2, remove_last_n).with(Meta::Items(&[])),
    b("List.Range", 2, 3, range).with(Meta::Items(&[])),
    b("List.Reverse", 1, 1, reverse).with(Meta::Items(&[])),
    b("List.Distinct", 1, 2, distinct).with(Meta::First(&[])),
    b("List.Sort", 1, 2, sort).with(Meta::First(&[])),
    b("List.Transform", 2, 2, transform).with(Meta::Items(&[])),
    b("List.TransformMany", 3, 3, transform_many).with(Meta::First(&[])),
    b("List.Select", 2, 2, select).with(Meta::Items(&[])),
    b("List.Contains", 2, 3, contains),
    b("List.ContainsAny", 2, 3, contains_any),
    b("List.ContainsAll", 2, 3, contains_all),
    b("List.PositionOf", 2, 4, position_of),
    b("List.Combine", 1, 1, combine).with(Meta::Nested),
    b("List.Zip", 1, 1, zip).with(Meta::Nested),
    b("List.Numbers", 2, 3, numbers),
    b("List.Dates", 3, 3, dates),
    b("List.DateTimes", 3, 3, datetimes),
    b("List.Durations", 3, 3, durations),
    b("List.Times", 3, 3, times),
    b("List.Repeat", 2, 2, repeat).with(Meta::Items(&[])),
    b("List.RemoveNulls", 1, 1, remove_nulls).with(Meta::First(&[])),
    b("List.RemoveItems", 2, 2, remove_items).with(Meta::First(&[])),
    b("List.Difference", 2, 3, difference).with(Meta::First(&[])),
    b("List.Intersect", 1, 2, intersect).with(Meta::Nested),
    b("List.Union", 1, 2, union).with(Meta::Nested),
    b("List.Accumulate", 3, 3, accumulate).with(Meta::Items(&[1])),
    b("List.Generate", 3, 4, generate).with(Meta::Items(&[])),
    b("List.AnyTrue", 1, 1, any_true),
    b("List.AllTrue", 1, 1, all_true),
    b("List.MatchesAny", 2, 2, matches_any),
    b("List.MatchesAll", 2, 2, matches_all),
    b("List.Single", 1, 1, single).with(Meta::Items(&[])),
    b("List.SingleOrDefault", 1, 2, single_or_default).with(Meta::Items(&[1])),
    b("List.Buffer", 1, 1, identity).with(Meta::Items(&[])),
    b("List.InsertRange", 3, 3, insert_range).with(Meta::Items(&[])),
    b("List.ReplaceValue", 4, 4, replace_value).with(Meta::First(&[])),
    b("List.Split", 2, 2, split).with(Meta::First(&[])),
    b("List.Alternate", 2, 4, alternate).with(Meta::Items(&[])),
    b("List.StandardDeviation", 1, 1, std_dev),
    b("List.Mode", 1, 2, mode).with(Meta::First(&[])),
];

fn identity(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(arg(a, 0).clone())
}

fn count_fn(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::num(list(arg(a, 0))?.len() as f64))
}

fn non_null_count(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::num(
        items(arg(a, 0))?.iter().filter(|v| !v.is_null()).count() as f64,
    ))
}

fn is_empty(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::Logical(list(arg(a, 0))?.is_empty()))
}

/// Numbers or durations, nulls skipped; two values that do not add are the error of adding them.
pub(crate) fn numeric(interp: &mut Interp, v: &Value) -> Res<(Vec<f64>, bool)> {
    let xs = items(v)?;
    interp.tick(xs.len() as u64)?;
    let mut out = Vec::with_capacity(xs.len());
    let mut first: Option<&Value> = None;
    for x in xs.iter().filter(|x| !x.is_null()) {
        match (x, *first.get_or_insert(x)) {
            (Value::Number(n), Value::Number(_)) => out.push(n.f()),
            (Value::Duration(d), Value::Duration(_)) => out.push(*d as f64),
            (_, f @ (Value::Number(_) | Value::Duration(_))) => return interp.op_error("+", f, x),
            _ => return conv_err(x, "Number"),
        }
    }
    Ok((out, matches!(first, Some(Value::Duration(_)))))
}

fn wrap(n: f64, durations: bool) -> Res<Value> {
    if durations {
        Ok(Value::Duration(crate::m::eval::ticks_from_f64(n)?))
    } else {
        Ok(Value::num(n))
    }
}

/// The numbers of a list as they are (nulls skipped), for `Precision.Decimal`; `None` when
/// the list holds durations.
fn exact_numbers(interp: &mut Interp, v: &Value) -> Res<Option<Vec<Num>>> {
    let xs = items(v)?;
    interp.tick(xs.len() as u64)?;
    let mut out = Vec::with_capacity(xs.len());
    for x in &xs {
        match x {
            Value::Null => {}
            Value::Number(n) => out.push(*n),
            Value::Duration(_) => return Ok(None),
            other => return conv_err(other, "Number"),
        }
    }
    Ok(Some(out))
}

/// The decimal sum of numbers (`Precision.Decimal`); `None` for an empty list.
fn decimal_sum(xs: &[Num]) -> Res<Option<Value>> {
    let mut it = xs.iter();
    let Some(first) = it.next() else {
        return Ok(None);
    };
    let Some(d) = first.dec() else {
        return expr_err("The number is out of the range of a decimal.");
    };
    let mut acc = Value::dec(d);
    for x in it {
        acc = match acc {
            Value::Number(s @ Num::D(_)) => super::misc::decimal_op(s, *x, BinOp::Add)?,
            // An overflow already gave an infinity.
            other => other,
        };
    }
    Ok(Some(acc))
}

fn sum(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if decimal_precision(arg(a, 1))?
        && let Some(xs) = exact_numbers(interp, arg(a, 0))?
    {
        return Ok(decimal_sum(&xs)?.unwrap_or(Value::Null));
    }
    let (xs, d) = numeric(interp, arg(a, 0))?;
    if xs.is_empty() {
        return Ok(Value::Null);
    }
    // (durations hold whole ticks, more of them past 28 years than a double tells apart)
    if d {
        let ticks = items(arg(a, 0))?.iter().fold(0i128, |sum, x| match x {
            Value::Duration(t) => sum.saturating_add(i128::from(*t)),
            _ => sum,
        });
        if let Ok(t) = i64::try_from(ticks) {
            return Ok(Value::Duration(t));
        }
    }
    wrap(xs.iter().sum(), d)
}

fn product(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let (xs, _) = numeric(interp, arg(a, 0))?;
    if xs.is_empty() {
        return Ok(Value::Null);
    }
    Ok(Value::num(xs.iter().product()))
}

/// `List.Average`. In double precision (the default) Desktop computes `x0 + Σ(x - x0) / n`
/// (deviations from the first value), which is what its last digits show; with
/// `Precision.Decimal`, the decimal sum divided by the count. Dates and times give a value of
/// their own type.
fn average(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if decimal_precision(arg(a, 1))?
        && let Some(xs) = exact_numbers(interp, arg(a, 0))?
    {
        let Some(s) = decimal_sum(&xs)? else {
            return Ok(Value::Null);
        };
        return match s {
            Value::Number(s @ Num::D(_)) => super::misc::decimal_op(s, Num::F(xs.len() as f64), BinOp::Div),
            other => Ok(other),
        };
    }
    if let Some(mean) = moments_mean(interp, &items(arg(a, 0))?)? {
        return Ok(mean);
    }
    let (xs, d) = numeric(interp, arg(a, 0))?;
    let Some(x0) = xs.first().copied() else {
        return Ok(Value::Null);
    };
    let dev: f64 = xs.iter().map(|x| x - x0).sum();
    wrap(x0 + dev / xs.len() as f64, d)
}

/// The mean of dates, times, datetimes or datetimezones (nulls skipped), as a value of their type:
/// a date's fraction of a day is dropped, a datetimezone has the first one's offset. `None` when
/// the first value is of another type; a value of another type than the first is an error.
fn moments_mean(interp: &mut Interp, xs: &[Value]) -> Res<Option<Value>> {
    let mut it = xs.iter().filter(|x| !x.is_null());
    let Some(first) = it.next() else {
        return Ok(None);
    };
    // days for a date, else ticks (at UTC for a datetimezone)
    let units = |v: &Value| match v {
        Value::Date(d) | Value::DateTime(d) | Value::Time(d) => Some(i128::from(*d)),
        Value::DateTimeZone(d, o) => Some(i128::from(*d) - i128::from(*o) * i128::from(TICKS_PER_MINUTE)),
        _ => None,
    };
    let Some(mut sum) = units(first) else {
        return Ok(None);
    };
    interp.tick(xs.len() as u64)?;
    let mut n: i128 = 1;
    for x in it {
        match units(x).filter(|_| x.kind() == first.kind()) {
            Some(u) => sum += u,
            None => return conv_err(x, super::kind_title(first.kind())),
        }
        n += 1;
    }
    let mean = i64::try_from(sum.div_euclid(n)).unwrap_or(i64::MAX);
    let v = match first {
        Value::Date(_) => Value::Date(mean),
        Value::Time(_) => Value::Time(mean),
        Value::DateTimeZone(_, o) => Value::DateTimeZone(
            mean.saturating_add(i64::from(*o).saturating_mul(TICKS_PER_MINUTE)),
            *o,
        ),
        _ => Value::DateTime(mean),
    };
    in_range(v).map(Some)
}

/// `List.Median`: the middle of the non-null values, ordered by the comparison criterion; with two
/// middle ones, their average when every value is a datetime, a duration, a number or a time, else
/// the first of the two.
fn median(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = items(arg(a, 0))?;
    if arg(a, 1).is_null() && l.iter().all(|x| x.is_null() || matches!(x, Value::Number(_))) {
        return median_of_numbers(interp, arg(a, 0));
    }
    let l: Vec<Value> = l.into_iter().filter(|x| !x.is_null()).collect();
    let averaged = |k: Kind| matches!(k, Kind::DateTime | Kind::Duration | Kind::Number | Kind::Time);
    let average_two = l
        .first()
        .is_some_and(|f| averaged(f.kind()) && l.iter().all(|x| x.kind() == f.kind()));
    let sorted = sort_values(interp, l, arg(a, 1))?;
    let n = sorted.len();
    let low = sorted
        .get(n.saturating_sub(1) / 2)
        .cloned()
        .unwrap_or(Value::Null);
    match sorted.get(n / 2) {
        Some(high) if n % 2 == 0 && average_two => {
            average(interp, &[Value::list(vec![low, high.clone()]), Value::Null])
        }
        _ => Ok(low),
    }
}

fn median_of_numbers(interp: &mut Interp, l: &Value) -> Res<Value> {
    let (mut xs, d) = numeric(interp, l)?;
    if xs.is_empty() {
        return Ok(Value::Null);
    }
    xs.sort_by(f64::total_cmp);
    let n = xs.len();
    let m = if n % 2 == 1 {
        xs.get(n / 2).copied().unwrap_or(0.0)
    } else {
        (xs.get(n / 2 - 1).copied().unwrap_or(0.0) + xs.get(n / 2).copied().unwrap_or(0.0)) / 2.0
    };
    wrap(m, d)
}

fn std_dev(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let (xs, _) = numeric(interp, arg(a, 0))?;
    if xs.len() < 2 {
        return expr_err("The list must contain at least two values.");
    }
    let mean = xs.iter().sum::<f64>() / xs.len() as f64;
    let var = xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (xs.len() - 1) as f64;
    Ok(Value::num(var.sqrt()))
}

/// `List.Min` / `List.Max(list, default, comparisonCriteria, includeNulls)`: the first of the
/// smallest or largest values. A null, ordered before every value, counts only when `includeNulls`
/// is true.
fn extreme(interp: &mut Interp, a: &[Value], max: bool) -> Res<Value> {
    let xs = items(arg(a, 0))?;
    interp.tick(xs.len() as u64)?;
    let nulls = match arg(a, 3) {
        Value::Null => false,
        Value::Logical(b) => *b,
        other => return conv_err(other, "Logical"),
    };
    let by = Comparison::parse(arg(a, 2))?;
    let mut best: Option<(&Value, Value)> = None;
    for x in xs.iter().filter(|x| nulls || !x.plain().is_null()) {
        let k = by.key(interp, x)?;
        let better = match &best {
            None => true,
            Some((_, b)) => {
                let o = by.compare(interp, &k, b)?;
                if max { o.is_gt() } else { o.is_lt() }
            }
        };
        if better {
            best = Some((x, k));
        }
    }
    Ok(best.map_or_else(|| arg(a, 1).clone(), |(x, _)| x.clone()))
}

fn min(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    extreme(interp, a, false)
}

fn max(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    extreme(interp, a, true)
}

/// `List.Mode`: among the most frequent values, the one whose first appearance comes last
/// (Learn's example: `List.Mode({"A", 1, 2, 3, 3, 4, 5, 5})` is 5).
fn mode(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let counts = super::list_more::value_counts(interp, items(arg(a, 0))?, &Equation::parse(arg(a, 1))?)?;
    let max = counts.iter().map(|(_, c)| *c).max().unwrap_or(0);
    match counts.into_iter().rev().find(|(_, c)| *c == max) {
        Some((v, _)) => Ok(v),
        None => expr_err("The list is empty."),
    }
}

fn first(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match list(arg(a, 0))?.first() {
        Some(v) => v.clone().check(),
        None => Ok(arg(a, 1).clone()),
    }
}

fn last(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match list(arg(a, 0))?.last() {
        Some(v) => v.clone().check(),
        None => Ok(arg(a, 1).clone()),
    }
}

pub(crate) fn count_or_while(interp: &mut Interp, l: &[Value], v: &Value, rev: bool) -> Res<usize> {
    match v {
        Value::Function(_) => {
            let mut n = 0;
            let it: Vec<&Value> = if rev {
                l.iter().rev().collect()
            } else {
                l.iter().collect()
            };
            for x in it {
                interp.tick(1)?;
                match interp.call(v, vec![x.clone()])? {
                    Value::Logical(true) => n += 1,
                    _ => break,
                }
            }
            Ok(n)
        }
        Value::Null => Ok(1),
        other => count(other),
    }
}

fn first_n(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = list(arg(a, 0))?.clone();
    let n = count_or_while(interp, &l, arg(a, 1), false)?.min(l.len());
    Ok(Value::list(l.iter().take(n).cloned().collect()))
}

/// `List.LastN`: its page lists the count or condition as optional, and an error without it.
fn last_n(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = list(arg(a, 0))?.clone();
    if arg(a, 1).is_null() {
        return expr_err("List.LastN needs a count or a condition.");
    }
    let n = count_or_while(interp, &l, arg(a, 1), true)?.min(l.len());
    Ok(Value::list(l.iter().skip(l.len() - n).cloned().collect()))
}

fn skip(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = list(arg(a, 0))?.clone();
    let n = count_or_while(interp, &l, arg(a, 1), false)?.min(l.len());
    Ok(Value::list(l.iter().skip(n).cloned().collect()))
}

fn remove_last_n(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = list(arg(a, 0))?.clone();
    let n = count_or_while(interp, &l, arg(a, 1), true)?.min(l.len());
    Ok(Value::list(l.iter().take(l.len() - n).cloned().collect()))
}

fn range(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = list(arg(a, 0))?;
    let off = position(arg(a, 1), "offset")?.min(l.len());
    let n = match arg(a, 2) {
        Value::Null => l.len() - off,
        v => count(v)?.min(l.len() - off),
    };
    Ok(Value::list(l.iter().skip(off).take(n).cloned().collect()))
}

fn reverse(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::list(list(arg(a, 0))?.iter().rev().cloned().collect()))
}

pub(crate) fn ignore_case(v: &Value) -> bool {
    matches!(v, Value::Function(f) if matches!(&**f, Func::Native(Native::Comparer { ignore_case: true, .. })))
}

pub(crate) fn eq_ci(a: &Value, b: &Value, ci: bool) -> bool {
    match (a, b) {
        (Value::Text(x), Value::Text(y)) if ci => x.to_uppercase() == y.to_uppercase(),
        _ => values_equal(a, b),
    }
}

fn distinct(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let by = Equation::parse(arg(a, 1))?;
    let counts = super::list_more::value_counts(interp, items(arg(a, 0))?, &by)?;
    Ok(Value::list(counts.into_iter().map(|(v, _)| v).collect()))
}

fn sort(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let xs = items(arg(a, 0))?;
    Ok(Value::list(sort_values(interp, xs, arg(a, 1))?))
}

/// `xs` sorted by the comparison criteria `crit` of `List.Sort` (stable).
pub(crate) fn sort_values(interp: &mut Interp, mut xs: Vec<Value>, crit: &Value) -> Res<Vec<Value>> {
    let n = xs.len() as u64;
    interp.tick(n.saturating_mul(64 - n.leading_zeros() as u64))?;
    let (desc, key) = match crit {
        Value::Null => (false, None),
        Value::Number(n) => (n.f() == 1.0, None),
        f if super::criteria::selects_key(f) => (false, Some(f.clone())),
        Value::List(l) => {
            let f = l.first().cloned();
            let desc = matches!(l.get(1), Some(Value::Number(n)) if n.f() == 1.0);
            if let Some(f) = f
                .as_ref()
                .filter(|f| Interp::arity(f) == 2 && !super::criteria::selects_key(f))
            {
                return sort_with_comparer(interp, xs, f, desc);
            }
            (desc, f)
        }
        f @ Value::Function(_) => return sort_with_comparer(interp, xs, f, false),
        other => return conv_err(other, "Number"),
    };
    let keys: Vec<Value> = match &key {
        Some(f) => xs
            .iter()
            .map(|x| interp.call(f, vec![x.clone()]))
            .collect::<Res<_>>()?,
        None => xs.iter().map(|x| x.plain().clone()).collect(),
    };
    let mut idx: Vec<usize> = (0..xs.len()).collect();
    idx.sort_by(|&i, &j| {
        let o = match (keys.get(i), keys.get(j)) {
            (Some(x), Some(y)) => compare_values(x, y, false),
            _ => std::cmp::Ordering::Equal,
        };
        if desc { o.reverse() } else { o }
    });
    let sorted: Vec<Value> = idx.iter().filter_map(|&i| xs.get(i).cloned()).collect();
    xs = sorted;
    Ok(xs)
}

/// `xs` sorted by a two-argument comparer (negative: the first goes first, 0: equal), stably.
fn sort_with_comparer(interp: &mut Interp, xs: Vec<Value>, f: &Value, desc: bool) -> Res<Vec<Value>> {
    merge_sort(xs, |x, y| {
        comparer_puts_second_first(interp, f, x.clone(), y.clone(), desc)
    })
}

/// Whether the comparer `f` orders `y` before `x` (`desc` reverses it; 0 keeps the order).
pub(crate) fn comparer_puts_second_first(
    interp: &mut Interp,
    f: &Value,
    x: Value,
    y: Value,
    desc: bool,
) -> Res<bool> {
    let c = match interp.call(f, vec![x, y])? {
        Value::Number(n) => n.f(),
        other => return conv_err(&other, "Number"),
    };
    Ok(if desc { c < 0.0 } else { c > 0.0 })
}

/// A stable merge sort of our own, so a comparer that is not a consistent order still gives
/// some order and never a panic; each comparison is one call of `second_first`, and its error
/// stops the sort.
pub(crate) fn merge_sort<T>(xs: Vec<T>, mut second_first: impl FnMut(&T, &T) -> Res<bool>) -> Res<Vec<T>> {
    let mut runs: Vec<Vec<T>> = xs.into_iter().map(|x| vec![x]).collect();
    while runs.len() > 1 {
        let mut next = Vec::with_capacity(runs.len().div_ceil(2));
        let mut it = runs.into_iter();
        while let Some(left) = it.next() {
            let Some(right) = it.next() else {
                next.push(left);
                break;
            };
            let mut merged = Vec::with_capacity(left.len() + right.len());
            let (mut l, mut r) = (left.into_iter().peekable(), right.into_iter().peekable());
            while let (Some(x), Some(y)) = (l.peek(), r.peek()) {
                let item = if second_first(x, y)? { r.next() } else { l.next() };
                merged.extend(item);
            }
            merged.extend(l);
            merged.extend(r);
            next.push(merged);
        }
        runs = next;
    }
    Ok(runs.into_iter().next().unwrap_or_default())
}

fn transform(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = list(arg(a, 0))?.clone();
    let f = func(arg(a, 1))?.clone();
    let mut out = Vec::with_capacity(l.len());
    for x in l.iter() {
        interp.tick(1)?;
        // an item that is an error stays one, without the others
        out.push(match x {
            Value::Error(_) => x.clone(),
            x => Value::store(interp.call_whole(&f, vec![x.clone()]))?,
        });
    }
    Ok(Value::list(out))
}

fn transform_many(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = items(arg(a, 0))?;
    let coll = func(arg(a, 1))?.clone();
    let res = func(arg(a, 2))?.clone();
    let mut out = Vec::new();
    for x in &l {
        let inner = interp.call_whole(&coll, vec![x.clone()])?;
        for y in items(&inner.woven())? {
            interp.tick(1)?;
            out.push(Value::store(interp.call_whole(&res, vec![x.clone(), y]))?);
            interp.check_rows(out.len())?;
        }
    }
    Ok(Value::list(out))
}

fn select(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = items(arg(a, 0))?;
    let f = func(arg(a, 1))?.clone();
    let mut out = Vec::new();
    for x in l {
        interp.tick(1)?;
        match interp.call(&f, vec![x.clone()])? {
            Value::Logical(true) => out.push(x),
            Value::Logical(false) | Value::Null => {}
            other => return conv_err(&other, "Logical"),
        }
    }
    Ok(Value::list(out))
}

fn contains(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    contains_each(
        interp,
        arg(a, 0),
        std::slice::from_ref(arg(a, 1)),
        arg(a, 2),
        true,
    )
}

/// Whether every one of `wanted` (`all`), or one of them, is in the list, by the equation criteria.
fn contains_each(interp: &mut Interp, l: &Value, wanted: &[Value], by: &Value, all: bool) -> Res<Value> {
    let l = items(l)?;
    interp.tick((l.len() as u64).saturating_mul(wanted.len() as u64))?;
    let by = Equation::parse(by)?;
    let keys = by.keys(interp, &l)?;
    for (i, w) in wanted.iter().enumerate() {
        interp.check_pace(i, keys.len())?;
        let k = by.key(interp, w)?;
        if by.find(interp, &keys, &k)?.is_some() != all {
            return Ok(Value::Logical(!all));
        }
    }
    Ok(Value::Logical(all))
}

fn contains_any(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    contains_each(interp, arg(a, 0), &items(arg(a, 1))?, arg(a, 2), false)
}

fn contains_all(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    contains_each(interp, arg(a, 0), &items(arg(a, 1))?, arg(a, 2), true)
}

fn position_of(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let hits = super::list_more::matching(interp, arg(a, 0), std::slice::from_ref(arg(a, 1)), arg(a, 3))?;
    super::list_more::occurrence(arg(a, 2), hits)
}

fn combine(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let ls = items(arg(a, 0))?;
    let mut out = Vec::new();
    for l in &ls {
        let l = list(l)?;
        interp.tick(l.len() as u64)?;
        out.extend(l.iter().cloned());
        interp.check_rows(out.len())?;
    }
    Ok(Value::list(out))
}

/// Most values in the items `List.Zip` makes, as many as the cells of a table read from a file.
const MAX_ZIPPED: u64 = 100_000_000;

fn zip(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let ls: Vec<Rc<Values>> = items(arg(a, 0))?
        .iter()
        .map(|l| list(l).cloned())
        .collect::<Res<_>>()?;
    let n = ls.iter().map(|l| l.len()).max().unwrap_or(0);
    // a value of each list in every item, the shorter lists' null
    let cells = (n as u64).saturating_mul(ls.len() as u64);
    if cells > MAX_ZIPPED {
        return fatal(crate::Error::LimitExceeded(format!(
            "List.Zip: more than {MAX_ZIPPED} values"
        )));
    }
    interp.tick(cells)?;
    Ok(Value::list(
        (0..n)
            .map(|i| {
                Value::list(
                    ls.iter()
                        .map(|l| l.get(i).cloned().unwrap_or(Value::Null))
                        .collect(),
                )
                .gathered()
            })
            .collect(),
    ))
}

fn generate_n(interp: &mut Interp, n: usize, mut f: impl FnMut(usize) -> Res<Value>) -> Res<Value> {
    interp.check_rows(n)?;
    interp.tick(n as u64)?;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        out.push(f(i)?);
    }
    Ok(Value::list(out))
}

fn numbers(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let start = number(arg(a, 0))?;
    let n = count(arg(a, 1))?;
    let step = opt_number(arg(a, 2))?.unwrap_or(1.0);
    generate_n(interp, n, |i| Ok(Value::num(start + step * i as f64)))
}

fn step_ticks(v: &Value) -> Res<i64> {
    match v {
        Value::Duration(d) => Ok(*d),
        other => conv_err(other, "Duration"),
    }
}

fn dates(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let Value::Date(start) = arg(a, 0) else {
        return conv_err(arg(a, 0), "Date");
    };
    let start = *start;
    let n = count(arg(a, 1))?;
    let step = step_ticks(arg(a, 2))?;
    generate_n(interp, n, |i| {
        let ticks = step
            .checked_mul(i as i64)
            .and_then(|x| x.checked_add(start.checked_mul(TICKS_PER_DAY)?));
        match ticks {
            Some(ticks) => in_range(Value::Date(ticks.div_euclid(TICKS_PER_DAY))),
            None => expr_err("The date is out of range."),
        }
    })
}

fn datetimes(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let Value::DateTime(start) = arg(a, 0) else {
        return conv_err(arg(a, 0), "DateTime");
    };
    let start = *start;
    let n = count(arg(a, 1))?;
    let step = step_ticks(arg(a, 2))?;
    generate_n(interp, n, |i| {
        match step.checked_mul(i as i64).and_then(|x| x.checked_add(start)) {
            Some(ticks) => in_range(Value::DateTime(ticks)),
            None => expr_err("The datetime is out of range."),
        }
    })
}

fn durations(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let start = step_ticks(arg(a, 0))?;
    let n = count(arg(a, 1))?;
    let step = step_ticks(arg(a, 2))?;
    generate_n(interp, n, |i| {
        match step.checked_mul(i as i64).and_then(|x| x.checked_add(start)) {
            Some(ticks) => Ok(Value::Duration(ticks)),
            None => expr_err("The duration is out of range."),
        }
    })
}

fn times(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let Value::Time(start) = arg(a, 0) else {
        return conv_err(arg(a, 0), "Time");
    };
    let start = *start;
    let n = count(arg(a, 1))?;
    let step = step_ticks(arg(a, 2))?;
    generate_n(interp, n, |i| {
        match step.checked_mul(i as i64).and_then(|x| x.checked_add(start)) {
            Some(ticks) if (0..TICKS_PER_DAY).contains(&ticks) => Ok(Value::Time(ticks)),
            _ => expr_err("The time is out of range."),
        }
    })
}

fn repeat(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = list(arg(a, 0))?.clone();
    let n = count(arg(a, 1))?;
    let total = l.len().saturating_mul(n);
    generate_n(interp, total, |i| {
        Ok(l.get(i % l.len().max(1)).cloned().unwrap_or(Value::Null))
    })
}

fn remove_nulls(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::list(
        list(arg(a, 0))?
            .iter()
            .filter(|v| !v.plain().is_null())
            .cloned()
            .collect(),
    ))
}

fn remove_items(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = items(arg(a, 0))?;
    let r = items(arg(a, 1))?;
    interp.tick((l.len() as u64).saturating_mul(r.len() as u64))?;
    let mut out = Vec::new();
    for (i, x) in l.into_iter().enumerate() {
        interp.check_pace(i, r.len())?;
        if !r.iter().any(|y| values_equal(x.plain(), y)) {
            out.push(x);
        }
    }
    Ok(Value::list(out))
}

fn difference(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = items(arg(a, 0))?;
    let r = items(arg(a, 1))?;
    interp.tick((l.len() as u64).saturating_mul(r.len() as u64))?;
    let by = Equation::parse(arg(a, 2))?;
    let mut r = by.keys(interp, &r)?;
    let mut out = Vec::new();
    for (i, x) in l.into_iter().enumerate() {
        interp.check_pace(i, r.len())?;
        let k = by.key(interp, &x)?;
        match by.find(interp, &r, &k)? {
            Some(p) => {
                r.remove(p);
            }
            None => out.push(x),
        }
    }
    Ok(Value::list(out))
}

fn intersect(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let ls: Vec<Vec<Value>> = items(arg(a, 0))?.iter().map(items).collect::<Res<_>>()?;
    let by = Equation::parse(arg(a, 1))?;
    let Some((first, rest)) = ls.split_first() else {
        return Ok(Value::list(Vec::new()));
    };
    let mut rest: Vec<Vec<Value>> = rest.iter().map(|l| by.keys(interp, l)).collect::<Res<_>>()?;
    let mut out = Vec::new();
    for x in first {
        interp.tick(rest.len() as u64 + 1)?;
        let k = by.key(interp, x)?;
        let pos: Vec<Option<usize>> = rest.iter().map(|l| by.find(interp, l, &k)).collect::<Res<_>>()?;
        if pos.iter().all(Option::is_some) {
            for (l, p) in rest.iter_mut().zip(pos) {
                if let Some(p) = p {
                    l.remove(p);
                }
            }
            out.push(x.clone());
        }
    }
    Ok(Value::list(out))
}

fn union(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let ls: Vec<Vec<Value>> = items(arg(a, 0))?.iter().map(items).collect::<Res<_>>()?;
    let by = Equation::parse(arg(a, 1))?;
    let mut out: Vec<Value> = Vec::new();
    let mut keys: Vec<Value> = Vec::new();
    for l in ls {
        // the values of the lists before this one that none of its own has matched
        let mut free: Vec<usize> = (0..out.len()).collect();
        for x in l {
            interp.tick(free.len() as u64 + 1)?;
            let k = by.key(interp, &x)?;
            let mut hit = None;
            for (at, &i) in free.iter().enumerate() {
                if let Some(y) = keys.get(i)
                    && by.same(interp, y, &k)?
                {
                    hit = Some(at);
                    break;
                }
            }
            match hit {
                Some(at) => {
                    free.remove(at);
                }
                None => {
                    out.push(x);
                    keys.push(k);
                }
            }
        }
    }
    Ok(Value::list(out))
}

fn accumulate(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = items(arg(a, 0))?;
    let mut acc = arg(a, 1).clone();
    let f = func(arg(a, 2))?.clone();
    for x in l {
        interp.tick(1)?;
        acc = interp.call_whole(&f, vec![acc, x])?;
    }
    Ok(acc)
}

fn generate(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let init = func(arg(a, 0))?.clone();
    let cond = func(arg(a, 1))?.clone();
    let next = func(arg(a, 2))?.clone();
    let sel = arg(a, 3).clone();
    let mut state = interp.call_whole(&init, vec![])?;
    let mut out = Vec::new();
    loop {
        interp.tick(1)?;
        match interp.call(&cond, vec![state.clone()])? {
            Value::Logical(true) => {}
            Value::Logical(false) => break,
            other => return conv_err(&other, "Logical"),
        }
        out.push(match &sel {
            Value::Null => state.clone(),
            f => interp.call_whole(f, vec![state.clone()])?,
        });
        interp.check_rows(out.len())?;
        state = interp.call_whole(&next, vec![state])?;
    }
    Ok(Value::list(out))
}

fn any_true(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::Logical(
        items(arg(a, 0))?
            .iter()
            .any(|v| matches!(v, Value::Logical(true))),
    ))
}

fn all_true(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::Logical(
        items(arg(a, 0))?
            .iter()
            .all(|v| matches!(v, Value::Logical(true))),
    ))
}

fn matches(interp: &mut Interp, a: &[Value], all: bool) -> Res<Value> {
    let l = items(arg(a, 0))?;
    let f = func(arg(a, 1))?.clone();
    for x in l {
        interp.tick(1)?;
        let hit = matches!(interp.call(&f, vec![x])?, Value::Logical(true));
        if hit != all {
            return Ok(Value::Logical(!all));
        }
    }
    Ok(Value::Logical(all))
}

fn matches_any(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    matches(interp, a, false)
}

fn matches_all(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    matches(interp, a, true)
}

fn single(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = list(arg(a, 0))?;
    match l.as_slice() {
        [] => not_enough(&arg(a, 0).unwoven()),
        [v] => v.clone().check(),
        _ => too_many(&arg(a, 0).unwoven()),
    }
}

fn single_or_default(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = list(arg(a, 0))?;
    match l.as_slice() {
        [] => Ok(arg(a, 1).clone()),
        [v] => v.clone().check(),
        _ => too_many(&arg(a, 0).unwoven()),
    }
}

fn insert_range(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = list(arg(a, 0))?.clone();
    let i = position(arg(a, 1), "index")?;
    let v = list(arg(a, 2))?.clone();
    if i > l.len() {
        return out_of_range("index", arg(a, 1));
    }
    interp.check_rows(l.len().saturating_add(v.len()))?;
    let mut out: Vec<Value> = l.iter().take(i).cloned().collect();
    out.extend(v.iter().cloned());
    out.extend(l.iter().skip(i).cloned());
    Ok(Value::list(out))
}

fn replace_value(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = items(arg(a, 0))?;
    let replacer = func(arg(a, 3))?.clone();
    let mut out = Vec::with_capacity(l.len());
    for x in l {
        interp.tick(1)?;
        let made = interp.call_whole(&replacer, vec![x.clone(), arg(a, 1).clone(), arg(a, 2).clone()])?;
        // the library's replacers give the value itself when it is not the one replaced
        let kept = matches!(&x, Value::Described(_)) && !matches!(&made, Value::Described(_)) && {
            matches!(&replacer, Value::Function(f) if !matches!(&**f, Func::Closure { .. }))
                && values_equal(x.plain(), &made)
        };
        out.push(if kept { x } else { made });
    }
    Ok(Value::list(out))
}

fn split(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = list(arg(a, 0))?;
    let n = count(arg(a, 1))?;
    if n == 0 {
        return expr_err("The page size must be greater than zero.");
    }
    Ok(Value::list(
        l.chunks(n).map(|c| Value::list(c.to_vec()).gathered()).collect(),
    ))
}

fn alternate(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let l = list(arg(a, 0))?;
    let c = count(arg(a, 1))?;
    // Without a repeat interval, only the first `count` values (after the offset) are skipped.
    let r = opt_number(arg(a, 2))?.map_or(Ok(usize::MAX / 2), |_| count(arg(a, 2)))?;
    let off = opt_number(arg(a, 3))?.map_or(Ok(0), |_| count(arg(a, 3)))?;
    let period = c.saturating_add(r).max(1);
    Ok(Value::list(
        l.iter()
            .enumerate()
            .filter(|(i, _)| *i < off || (i - off) % period >= c)
            .map(|(_, v)| v.clone())
            .collect(),
    ))
}
