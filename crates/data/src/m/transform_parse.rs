//! A step's settings, read back from its M (the editor's step settings gear): the `{kind, …}`
//! that `query.apply_step` takes and that wrote the step, for the shapes `transform.rs` and
//! `transform_more.rs` write and that ask for values (Filter rows, a filter menu's value list,
//! Choose columns, Replace values, Group by, Merge queries, Append queries, Pivot column, Split
//! column, Custom column, Keep and Remove rows, Replace errors, Index column, Merge columns,
//! Conditional column, the column operations that take a value, and those that take none added
//! as a new column: Year, Is even…, Invoke custom function, Change type with a culture). Standard over several columns reads back
//! as the Custom column it is, its formula open to change. Changed Type reads back too: a type picked again for one of
//! its columns can take the place of the first.
//!
//! The step's text is parsed, never evaluated. A step whose M does not have one of these shapes
//! (typed in, or edited in the formula bar) has no settings: it is edited as M.

use serde_json::{Value as Json, json};

use super::ast::{BinOp, Expr, ListItem, TypeExpr, UnOp};
use super::catalog::{LibraryName, library_name};
use super::lexer::{Tok, tokenize};
use super::parser::parse;
use super::transform::{ColumnType, SplitAt};
use super::transform_more::{COLUMN_OPS, ColumnOp, OpArgs, Transition};
use super::value::{Kind, Value};
use crate::value::MS_PER_DAY;
use crate::{DateKind, Limits};

/// Longest step text read for settings, in bytes.
const MAX_TEXT: usize = 64 << 10;
/// Most list items read.
const MAX_ITEMS: usize = 4_096;

/// The settings of a step (`{kind, …}`) and the step it reads (its first argument), when its M
/// has one of the shapes the editor writes.
pub fn settings(step: &str, limits: &Limits) -> Option<(String, Json)> {
    if step.len() > MAX_TEXT {
        return None;
    }
    super::with_room(step, || Ok(settings_of(step, limits))).ok()?
}

/// [`settings`], on a stack with room for the tree of `step`.
fn settings_of(step: &str, limits: &Limits) -> Option<(String, Json)> {
    let e = parse(step, limits).ok()?;
    let (f, args) = call(&e)?;
    let first = args.first()?;
    let prev = match ident(first) {
        Some(p) => p.to_string(),
        // Merge columns in place reads the step through Table.TransformColumnTypes
        None if f == "Table.CombineColumns" => match call(first)? {
            ("Table.TransformColumnTypes", [p, _]) => ident(p)?.to_string(),
            _ => return None,
        },
        // Append queries reads the step as the first table of its list
        None if f == "Table.Combine" => return append(first, args.len()),
        None if f == "Table.ExpandListColumn" => return split_rows(first, args.get(1..)?),
        None => return None,
    };
    let rest = args.get(1..)?;
    let v = match f {
        "Table.SelectRows" => select_rows(rest)?,
        "Table.ReplaceValue" => replace_value(rest)?,
        "Table.Group" => group(rest)?,
        "Table.NestedJoin" => nested_join(rest)?,
        "Table.SplitColumn" => split(rest)?,
        "Table.Pivot" => pivot(rest)?,
        "Table.AddColumn" => add_column(rest, step, limits)?,
        "Table.SelectColumns" => {
            let [columns] = rest else { return None };
            let columns = texts(columns)?;
            if columns.is_empty() {
                return None;
            }
            json!({"kind": "keep_columns", "columns": columns})
        }
        "Table.TransformColumnTypes" => change_type(rest)?,
        "Table.Skip" => json!({"kind": "remove_top_rows", "count": count(rest.first()?)?}),
        "Table.RemoveLastN" => json!({"kind": "remove_bottom_rows", "count": count(rest.first()?)?}),
        "Table.FirstN" => json!({"kind": "keep_top_rows", "count": count(rest.first()?)?}),
        "Table.LastN" => json!({"kind": "keep_bottom_rows", "count": count(rest.first()?)?}),
        "Table.Range" => {
            let [a, b] = rest else { return None };
            json!({"kind": "keep_range", "first": count(a)?.checked_add(1)?, "count": count(b)?})
        }
        "Table.AlternateRows" => {
            let [a, b, c] = rest else { return None };
            json!({"kind": "remove_alternate_rows", "first": count(a)?.checked_add(1)?,
                "remove": count(b)?, "keep": count(c)?})
        }
        "Table.ReplaceErrorValues" => {
            let [pairs] = rest else { return None };
            let mut columns = Vec::new();
            let mut value = None;
            for p in list(pairs)? {
                let pair = list(p)?;
                let [c, v] = pair.as_slice() else { return None };
                let v = literal(v)?;
                if value.as_ref().is_some_and(|x| x != &v) {
                    return None;
                }
                columns.push(text(c)?);
                value = Some(v);
            }
            json!({"kind": "replace_errors", "columns": columns, "value": value?})
        }
        "Table.ExpandTableColumn" | "Table.ExpandRecordColumn" => {
            let (column, columns, names) = match rest {
                [c, cols] => (text(c)?, texts(cols)?, None),
                [c, cols, names] => (text(c)?, texts(cols)?, Some(texts(names)?)),
                _ => return None,
            };
            // the new names: the fields as they are, or `column.field` (the prefix)
            let prefixed: Vec<String> = columns.iter().map(|x| format!("{column}.{x}")).collect();
            let prefix = match names {
                None => false,
                Some(n) if n == prefixed => true,
                Some(n) if n == columns => false,
                Some(_) => return None,
            };
            json!({"kind": "expand", "column": column, "columns": columns, "prefix": prefix,
                "record": f == "Table.ExpandRecordColumn"})
        }
        "Table.AddIndexColumn" => {
            let [n, start, step, ..] = rest else { return None };
            json!({"kind": "add_index", "name": text(n)?, "start": int(start)?, "step": int(step)?})
        }
        "Table.CombineColumns" => combine(rest)?,
        "Table.TransformColumns" => transform_columns(rest)?,
        _ => return None,
    };
    Some((prev, v))
}

fn call(e: &Expr) -> Option<(&str, &[Expr])> {
    match e {
        Expr::Call(f, args) => Some((ident(f)?, args.as_slice())),
        _ => None,
    }
}

pub(super) fn ident(e: &Expr) -> Option<&str> {
    match e {
        Expr::Ident(n) => Some(n),
        _ => None,
    }
}

pub(super) fn text(e: &Expr) -> Option<String> {
    match e {
        Expr::Const(Value::Text(t)) => Some(t.to_string()),
        _ => None,
    }
}

fn number(e: &Expr) -> Option<f64> {
    match e {
        Expr::Const(Value::Number(n)) => Some(n.f()).filter(|x| x.is_finite()),
        Expr::Unary(UnOp::Neg, x) => number(x).map(|n| -n),
        _ => None,
    }
}

fn int(e: &Expr) -> Option<i64> {
    let n = number(e)?;
    // whole numbers within i64's exact range
    (n.fract() == 0.0 && n.abs() < 9.0e15).then_some(n as i64)
}

fn count(e: &Expr) -> Option<u64> {
    u64::try_from(int(e)?).ok()
}

fn list(e: &Expr) -> Option<Vec<&Expr>> {
    match e {
        Expr::List(items) if items.len() <= MAX_ITEMS => items
            .iter()
            .map(|i| match i {
                ListItem::One(x) => Some(x),
                ListItem::Range(..) => None,
            })
            .collect(),
        _ => None,
    }
}

fn texts(e: &Expr) -> Option<Vec<String>> {
    list(e)?.into_iter().map(text).collect()
}

/// A literal as `query.apply_step` takes it (`#date(…)` / `#datetime(…)` as objects).
fn literal(e: &Expr) -> Option<Json> {
    match e {
        Expr::Const(Value::Null) => Some(Json::Null),
        Expr::Const(Value::Logical(b)) => Some(json!(b)),
        Expr::Const(Value::Text(t)) => Some(json!(t.to_string())),
        Expr::Const(Value::Number(_)) | Expr::Unary(UnOp::Neg, _) => number(e).map(|n| json!(n)),
        Expr::Call(f, args) => match ident(f)? {
            "#date" | "#datetime" => {
                let n: Vec<u64> = args.iter().map(count).collect::<Option<_>>()?;
                match n.as_slice() {
                    [y, m, d] if ident(f) == Some("#date") => {
                        Some(json!({"date": format!("{y:04}-{m:02}-{d:02}")}))
                    }
                    [y, m, d, h, mi, s] if ident(f) == Some("#datetime") => Some(json!({
                        "datetime": format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}")
                    })),
                    _ => None,
                }
            }
            "#duration" => {
                let n: Vec<f64> = args.iter().map(number).collect::<Option<_>>()?;
                let [d, h, mi, s] = n.as_slice() else {
                    return None;
                };
                let ms = d * MS_PER_DAY as f64 + h * 3_600_000.0 + mi * 60_000.0 + s * 1_000.0;
                if !ms.is_finite() || ms.abs() >= 9.0e18 {
                    return None;
                }
                Some(json!(ms.round() as i64 as f64 / MS_PER_DAY as f64))
            }
            _ => None,
        },
        _ => None,
    }
}

/// The body of `each …`.
fn each(e: &Expr) -> Option<&Expr> {
    match e {
        Expr::Func(params, body) if params.len() == 1 && params.first().is_some_and(|p| &*p.name == "_") => {
            Some(body)
        }
        _ => None,
    }
}

/// `[Column]` inside `each`.
fn field(e: &Expr) -> Option<String> {
    match e {
        Expr::Field(of, name, false) if ident(of) == Some("_") => Some(name.to_string()),
        _ => None,
    }
}

/// A value, or `{column}` for the row's value of a column (a conditional column's).
fn operand(e: &Expr) -> Option<Json> {
    literal(e).or_else(|| field(e).map(|c| json!({"column": c})))
}

/// One filter comparison: (column, op, value).
fn condition(e: &Expr) -> Option<(String, &'static str, Json)> {
    compared(e, literal)
}

/// [`condition`], what the column is compared with read by `value`.
fn compared(e: &Expr, value: fn(&Expr) -> Option<Json>) -> Option<(String, &'static str, Json)> {
    match e {
        Expr::Binary(op, a, b) => {
            let column = field(a)?;
            let v = value(b)?;
            let op = match (op, v.is_null()) {
                (BinOp::Eq, true) => "is_null",
                (BinOp::Ne, true) => "is_not_null",
                (BinOp::Eq, false) => "equals",
                (BinOp::Ne, false) => "not_equals",
                (BinOp::Gt, _) => "greater",
                (BinOp::Ge, _) => "greater_or_equal",
                (BinOp::Lt, _) => "less",
                (BinOp::Le, _) => "less_or_equal",
                _ => return None,
            };
            Some((column, op, v))
        }
        Expr::Unary(UnOp::Not, x) => {
            let (c, op, v) = compared(x, value)?;
            (op == "contains").then_some((c, "not_contains", v))
        }
        Expr::Call(..) => {
            let (f, args) = call(e)?;
            let [a, b] = args else { return None };
            let op = match f {
                "Text.Contains" => "contains",
                "Text.StartsWith" => "begins_with",
                "Text.EndsWith" => "ends_with",
                _ => return None,
            };
            // (a text, or what `value` reads beside the values)
            let v = value(b).filter(|v| v.is_string() || v.is_object())?;
            Some((field(a)?, op, v))
        }
        _ => None,
    }
}

fn select_rows(rest: &[Expr]) -> Option<Json> {
    let [f] = rest else { return None };
    let body = each(f)?;
    let Some((column, op, value)) = condition(body) else {
        return filter_values(body);
    };
    let mut v = json!({"kind": "filter_rows", "column": column, "op": op});
    if !op.starts_with("is_") {
        v["value"] = value;
    }
    Some(v)
}

/// A filter menu's value list: `[C] = a or [C] = b …` (`<>` joined by `and`: every value but
/// these), or `List.Contains({a, b}, [C])` and its `not`. One value is a [`condition`].
fn filter_values(body: &Expr) -> Option<Json> {
    let (column, values, exclude) = match body {
        Expr::Binary(BinOp::Or, ..) => values_of(body, BinOp::Or, BinOp::Eq).map(|(c, v)| (c, v, false))?,
        Expr::Binary(BinOp::And, ..) => values_of(body, BinOp::And, BinOp::Ne).map(|(c, v)| (c, v, true))?,
        Expr::Unary(UnOp::Not, x) => list_contains(x).map(|(c, v)| (c, v, true))?,
        other => list_contains(other).map(|(c, v)| (c, v, false))?,
    };
    Some(json!({"kind": "filter_values", "column": column, "values": values, "exclude": exclude}))
}

/// The values of `[C] cmp a join [C] cmp b …`, all on one column.
fn values_of(e: &Expr, join: BinOp, cmp: BinOp) -> Option<(String, Vec<Json>)> {
    let mut column: Option<String> = None;
    let mut values = Vec::new();
    // the operands in order, without recursion (a long list nests deeply)
    let mut stack = vec![e];
    while let Some(x) = stack.pop() {
        match x {
            Expr::Binary(op, a, b) if *op == join => {
                stack.push(b);
                stack.push(a);
            }
            Expr::Binary(op, a, b) if *op == cmp => {
                let c = field(a)?;
                if column.as_ref().is_some_and(|x| *x != c) {
                    return None;
                }
                column = Some(c);
                values.push(literal(b)?);
            }
            _ => return None,
        }
        if values.len().checked_add(stack.len())? > MAX_ITEMS {
            return None;
        }
    }
    Some((column?, values))
}

/// `List.Contains({a, b}, [C])`.
fn list_contains(e: &Expr) -> Option<(String, Vec<Json>)> {
    let (f, args) = call(e)?;
    let [items, c] = args else { return None };
    if f != "List.Contains" {
        return None;
    }
    let values: Vec<Json> = list(items)?.into_iter().map(literal).collect::<Option<_>>()?;
    if values.is_empty() {
        return None;
    }
    Some((field(c)?, values))
}

/// `Table.Combine({prev, Other…})` (Append queries; `n`: the call's argument count).
fn append(tables: &Expr, n: usize) -> Option<(String, Json)> {
    if n != 1 {
        return None;
    }
    let items = list(tables)?;
    let (prev, others) = items.split_first()?;
    let others: Vec<String> = others
        .iter()
        .map(|o| ident(o).map(str::to_string))
        .collect::<Option<_>>()?;
    if others.is_empty() {
        return None;
    }
    Some((
        ident(prev)?.to_string(),
        json!({"kind": "append", "others": others}),
    ))
}

/// `Table.Pivot(prev, List.Distinct(prev[Column]), "Column", "Values"[, List.Sum])`.
fn pivot(rest: &[Expr]) -> Option<Json> {
    let (column, values, agg) = match rest {
        [_, c, v] => (text(c)?, text(v)?, "none"),
        [_, c, v, a] => (
            text(c)?,
            text(v)?,
            match ident(a)? {
                "List.Sum" => "sum",
                "List.Average" => "average",
                "List.Median" => "median",
                "List.Min" => "min",
                "List.Max" => "max",
                "List.Count" => "count",
                _ => return None,
            },
        ),
        _ => return None,
    };
    Some(json!({"kind": "pivot", "column": column, "values": values, "aggregate": agg}))
}

fn replace_value(rest: &[Expr]) -> Option<Json> {
    let [find, replace, replacer, columns] = rest else {
        return None;
    };
    if !matches!(ident(replacer)?, "Replacer.ReplaceText" | "Replacer.ReplaceValue") {
        return None;
    }
    Some(
        json!({"kind": "replace_values", "columns": texts(columns)?, "find": literal(find)?,
        "replace": literal(replace)?}),
    )
}

fn group(rest: &[Expr]) -> Option<Json> {
    let [keys, aggs] = rest else { return None };
    let mut out = Vec::new();
    for a in list(aggs)? {
        let items = list(a)?;
        let name = text(items.first()?)?;
        let body = each(items.get(1)?)?;
        let agg = match body {
            Expr::Ident(n) if &**n == "_" => json!({"name": name, "op": "all_rows"}),
            _ => {
                let (f, args) = call(body)?;
                match (f, args) {
                    ("Table.RowCount", [x]) if ident(x) == Some("_") => json!({"name": name, "op": "count"}),
                    ("Table.RowCount", [x]) => {
                        let (g, inner) = call(x)?;
                        if g != "Table.Distinct"
                            || inner.len() != 1
                            || inner.first().and_then(ident) != Some("_")
                        {
                            return None;
                        }
                        json!({"name": name, "op": "count_distinct"})
                    }
                    (f, [x]) => {
                        let op = match f {
                            "List.Sum" => "sum",
                            "List.Average" => "average",
                            "List.Median" => "median",
                            "List.Min" => "min",
                            "List.Max" => "max",
                            _ => return None,
                        };
                        json!({"name": name, "op": op, "column": field(x)?})
                    }
                    _ => return None,
                }
            }
        };
        out.push(agg);
    }
    Some(json!({"kind": "group_by", "keys": texts(keys)?, "aggregations": out}))
}

fn nested_join(rest: &[Expr]) -> Option<Json> {
    let [keys, other, other_keys, column, kind] = rest else {
        return None;
    };
    let join = match ident(kind)? {
        "JoinKind.LeftOuter" => "left_outer",
        "JoinKind.RightOuter" => "right_outer",
        "JoinKind.FullOuter" => "full_outer",
        "JoinKind.Inner" => "inner",
        "JoinKind.LeftAnti" => "left_anti",
        "JoinKind.RightAnti" => "right_anti",
        _ => return None,
    };
    Some(
        json!({"kind": "merge", "other": ident(other)?, "keys": texts(keys)?,
        "other_keys": texts(other_keys)?, "join": join, "column": text(column)?}),
    )
}

/// The characters one side of a transition names: `{"a".."z"}`, or every other one (`false`):
/// `(c) => not List.Contains({"a".."z"}, c)`.
fn characters(e: &Expr) -> Option<(char, char, bool)> {
    match e {
        Expr::List(items) => {
            let [ListItem::Range(from, to)] = items.as_slice() else {
                return None;
            };
            let one = |e: &Expr| {
                let t = text(e)?;
                let mut chars = t.chars();
                chars.next().filter(|_| chars.next().is_none())
            };
            Some((one(from)?, one(to)?, true))
        }
        Expr::Func(params, body) => {
            let [param] = params.as_slice() else { return None };
            let Expr::Unary(UnOp::Not, x) = &**body else {
                return None;
            };
            let (f, args) = call(x)?;
            let [items @ Expr::List(_), of] = args else {
                return None;
            };
            if f != "List.Contains" || ident(of)? != &*param.name {
                return None;
            }
            let (from, to, _) = characters(items)?;
            Some((from, to, false))
        }
        _ => None,
    }
}

/// Split column's settings but its column and what its parts become: how the text is cut (`at` only when it is not
/// everywhere).
fn cut(splitter: &Expr) -> Option<Json> {
    let (f, args) = call(splitter)?;
    let logical = |e: &Expr| match e {
        Expr::Const(Value::Logical(b)) => Some(*b),
        _ => None,
    };
    Some(match f {
        "Splitter.SplitTextByRepeatedLengths" => match args {
            [length] => json!({"kind": "split_length", "length": count(length)?}),
            [length, from_end] => {
                let mut v = json!({"kind": "split_length", "length": count(length)?});
                if logical(from_end)? {
                    v["at"] = json!(SplitAt::EachFromEnd.name());
                }
                v
            }
            _ => return None,
        },
        "Splitter.SplitTextByPositions" => {
            let positions: Vec<u64> = list(args.first()?)?
                .into_iter()
                .map(count)
                .collect::<Option<_>>()?;
            match (args, positions.as_slice()) {
                ([_], _) => json!({"kind": "split_positions", "positions": positions}),
                // so many characters, once
                ([_, from_end], [0, length]) => {
                    let at = if logical(from_end)? {
                        SplitAt::Last
                    } else {
                        SplitAt::First
                    };
                    json!({"kind": "split_length", "length": length, "at": at.name()})
                }
                _ => return None,
            }
        }
        "Splitter.SplitTextByCharacterTransition" => {
            let [before, after] = args else { return None };
            let transition = match (characters(before)?, characters(after)?) {
                (('a', 'z', true), ('A', 'Z', true)) => Transition::LowerToUpper,
                (('A', 'Z', true), ('a', 'z', true)) => Transition::UpperToLower,
                (('0', '9', true), ('0', '9', false)) => Transition::DigitToNonDigit,
                (('0', '9', false), ('0', '9', true)) => Transition::NonDigitToDigit,
                _ => return None,
            };
            json!({"kind": "split_transition", "transition": transition.name()})
        }
        "Splitter.SplitTextByDelimiter" => json!({"kind": "split_column", "delimiter": text(args.first()?)?}),
        "Splitter.SplitTextByEachDelimiter" => {
            let delimiters = texts(args.first()?)?;
            let [delimiter] = delimiters.as_slice() else {
                return None;
            };
            let from_end = args.get(2).map_or(Some(false), logical)?;
            let at = if from_end { SplitAt::Last } else { SplitAt::First };
            json!({"kind": "split_column", "delimiter": delimiter, "at": at.name()})
        }
        _ => return None,
    })
}

fn split(rest: &[Expr]) -> Option<Json> {
    let [column, splitter, names] = rest else {
        return None;
    };
    let mut v = cut(splitter)?;
    let parts = list(names)?.len();
    match v.get("positions").and_then(Json::as_array) {
        // the form names one column for each position
        Some(positions) if positions.len() != parts => return None,
        Some(_) => {}
        None => v["parts"] = json!(parts),
    }
    v["column"] = json!(text(column)?);
    Some(v)
}

/// Split column into rows: `Table.ExpandListColumn(Table.TransformColumns(prev, {{column, splitter, …}}), column)`.
fn split_rows(split: &Expr, rest: &[Expr]) -> Option<(String, Json)> {
    let ("Table.TransformColumns", [prev, pairs]) = call(split)? else {
        return None;
    };
    let [expanded] = rest else { return None };
    let pairs = list(pairs)?;
    let [pair] = pairs.as_slice() else { return None };
    let pair = list(pair)?;
    let (column, splitter) = match pair.as_slice() {
        [c, s] | [c, s, _] => (text(c)?, s),
        _ => return None,
    };
    if text(expanded)? != column {
        return None;
    }
    let mut v = cut(splitter)?;
    v["column"] = json!(column);
    v["rows"] = json!(true);
    Some((ident(prev)?.to_string(), v))
}

/// The parts of `a & b & c`, in order.
fn concat<'a>(e: &'a Expr, out: &mut Vec<&'a Expr>) {
    match e {
        Expr::Binary(BinOp::Concat, a, b) => {
            concat(a, out);
            concat(b, out);
        }
        other => out.push(other),
    }
}

fn add_column(rest: &[Expr], step: &str, limits: &Limits) -> Option<Json> {
    let name = text(rest.first()?)?;
    let body = each(rest.get(1)?)?;
    let args = arg_texts(step, limits)?;
    // a step whose column has another type than its window gives is a custom column: OK would write it with
    // the window's
    let ty = args.get(3).map(|t| t.trim());
    if let Some(v) = conditional(&name, body).filter(|_| ty.is_none()) {
        return Some(v);
    }
    if let Some(v) = merged_texts(&name, body).filter(|_| ty.is_none_or(|t| t == "type text")) {
        return Some(v);
    }
    if let Some(v) = invoked(&name, body).filter(|_| rest.len() == 2) {
        return Some(v);
    }
    if let Some(ty) = ty
        && let Some((op, column, mut v)) = column_op(body)
        && op_type(op, &v) == Some(ty)
    {
        v["kind"] = json!("column_op");
        v["op"] = json!(op);
        v["columns"] = json!([column]);
        v["add"] = json!(true);
        v["name"] = json!(name);
        return Some(v);
    }
    if rest.len() == 3
        && let Some((op, column)) = plain_op(body, args.get(3)?)
    {
        return Some(json!({"kind": "column_op", "op": op, "columns": [column], "add": true, "name": name}));
    }
    custom_column(&name, &args)
}

/// The type of the column the operation `op` adds, its values those of `v`.
fn op_type(op: &str, v: &Json) -> Option<&'static str> {
    let text = |k: &str| v.get(k).and_then(Json::as_str).map(str::to_string);
    let count = |k: &str| v.get(k).and_then(Json::as_u64);
    let values = OpArgs {
        text: text("text"),
        end: text("end"),
        count: count("count"),
        start: count("start"),
        number: v.get("number").and_then(Json::as_f64),
    };
    ColumnOp::from_name(op, &values).ok().map(|x| x.ty())
}

/// Invoke custom function: `F([Column], 5)`, `F` a query (not a function of the library), each
/// argument a column or a literal.
fn invoked(name: &str, body: &Expr) -> Option<Json> {
    let (f, args) = call(body)?;
    if library_name(f) != LibraryName::Unknown {
        return None;
    }
    let arguments: Vec<Json> = args
        .iter()
        .map(|a| match field(a) {
            Some(c) => Some(json!({"column": c})),
            None => literal(a).map(|v| json!({"value": v})),
        })
        .collect::<Option<_>>()?;
    Some(json!({"kind": "invoke_function", "function": f, "arguments": arguments, "name": name}))
}

/// A column operation that takes no value, added as a new column as BIcraft writes it:
/// `F([Column])` typed as the operation's values are. (op, column read).
fn plain_op(body: &Expr, ty: &str) -> Option<(&'static str, String)> {
    let (f, args) = call(body)?;
    let [a] = args else { return None };
    let column = field(a)?;
    let want = format!("{f}(_)");
    let (name, mut op) = COLUMN_OPS
        .iter()
        .filter(|x| x.1.is_empty())
        .find_map(|(name, _)| {
            let op = ColumnOp::from_name(name, &OpArgs::default()).ok()?;
            (op.apply("_") == want).then_some((*name, op))
        })?;
    let mut typed = |kind| {
        op.reads(kind);
        ty.trim() == op.ty()
    };
    let kinds = [DateKind::Date, DateKind::Time, DateKind::DateTimeZone];
    (typed(None) || kinds.into_iter().any(|k| typed(Some(k)))).then_some((name, column))
}

/// Custom column: `Table.AddColumn(prev, "Name", each <formula>[, type])`, its formula the M
/// text as written (`args`: each argument's text) and its type one of Change type's.
fn custom_column(name: &str, args: &[&str]) -> Option<Json> {
    let (formula, ty) = match args {
        [_, _, f] => (f, None),
        [_, _, f, t] => (f, Some(ColumnType::ALL.into_iter().find(|x| x.m() == t.trim())?)),
        _ => return None,
    };
    let formula = formula.trim().strip_prefix("each")?;
    // `each` as a word, not the start of a longer name
    if formula.starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.') {
        return None;
    }
    let formula = formula.trim();
    if formula.is_empty() {
        return None;
    }
    let mut v = json!({"kind": "add_column", "name": name, "formula": formula});
    if let Some(t) = ty {
        v["type"] = json!(t.name());
    }
    Some(v)
}

/// The text of each argument of the call that is the whole of `step` (`F(a, b, …)`), as
/// written; none when `step` is not one call.
fn arg_texts<'a>(step: &'a str, limits: &Limits) -> Option<Vec<&'a str>> {
    let toks = tokenize(step, limits).ok()?;
    let mut it = toks.iter();
    if !matches!(it.next()?.tok, Tok::Ident(_)) {
        return None;
    }
    let open = it.next()?;
    if open.tok != Tok::Punct("(") {
        return None;
    }
    let (mut depth, mut start, mut out, mut closed) = (1usize, open.end, Vec::new(), false);
    for t in it {
        match &t.tok {
            Tok::Eof => break,
            _ if closed => return None,
            Tok::Punct("(" | "[" | "{") => depth = depth.checked_add(1)?,
            Tok::Punct(")" | "]" | "}") => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    out.push(step.get(start..t.start)?);
                    closed = true;
                }
            }
            Tok::Punct(",") if depth == 1 => {
                out.push(step.get(start..t.start)?);
                start = t.end;
            }
            _ => {}
        }
        if out.len() > MAX_ITEMS {
            return None;
        }
    }
    closed.then_some(out)
}

fn conditional(name: &str, body: &Expr) -> Option<Json> {
    let mut rules = Vec::new();
    let mut e = body;
    while let Expr::If(c, then, otherwise) = e {
        let (column, op, value) = compared(c, operand)?;
        let mut r = json!({"column": column, "op": op, "output": operand(then)?});
        if !op.starts_with("is_") {
            r["value"] = value;
        }
        rules.push(r);
        e = otherwise;
        if rules.len() > 100 {
            return None;
        }
    }
    if rules.is_empty() {
        return None;
    }
    Some(json!({"kind": "conditional_column", "name": name, "rules": rules, "otherwise": operand(e)?}))
}

/// `Text.Combine({Text.From([A]), …}, "d")` (Add column › Merge columns).
fn merged_texts(name: &str, body: &Expr) -> Option<Json> {
    let (f, args) = call(body)?;
    let [parts, d] = args else { return None };
    if f != "Text.Combine" {
        return None;
    }
    let columns: Vec<String> = list(parts)?
        .into_iter()
        .map(|p| {
            let (g, a) = call(p)?;
            (g == "Text.From" && a.len() == 1).then(|| a.first().and_then(field))?
        })
        .collect::<Option<_>>()?;
    Some(
        json!({"kind": "merge_columns", "columns": columns, "delimiter": text(d)?, "name": name,
        "add": true}),
    )
}

/// The types a step gives its columns, and the culture it reads them in.
fn change_type(rest: &[Expr]) -> Option<Json> {
    let (pairs, culture) = match rest {
        [pairs] => (pairs, None),
        [pairs, culture] => (pairs, Some(text(culture)?)),
        _ => return None,
    };
    let mut columns = Vec::new();
    for p in list(pairs)? {
        let pair = list(p)?;
        let [c, t] = pair.as_slice() else { return None };
        columns.push(json!({"column": text(c)?, "type": column_type(t)?.name()}));
    }
    if columns.is_empty() {
        return None;
    }
    let mut v = json!({"kind": "change_type", "columns": columns});
    if let Some(c) = culture {
        v["culture"] = json!(c);
    }
    Some(v)
}

/// A type as [`ColumnType::m`] writes it.
fn column_type(e: &Expr) -> Option<ColumnType> {
    let named = |m: &str| ColumnType::ALL.into_iter().find(|t| t.m() == m);
    match e {
        Expr::Ident(n) => named(n),
        Expr::Type(t) => match t.as_ref() {
            TypeExpr::Prim(t) if t.fields.is_none() && t.ext.is_none() && !t.nullable => {
                named(match t.kind {
                    Kind::Text => "type text",
                    Kind::Number => "type number",
                    Kind::Date => "type date",
                    Kind::DateTime => "type datetime",
                    Kind::DateTimeZone => "type datetimezone",
                    Kind::Time => "type time",
                    Kind::Duration => "type duration",
                    Kind::Logical => "type logical",
                    _ => return None,
                })
            }
            // `any` is nullable of itself
            TypeExpr::Prim(t) if t.kind == Kind::Any => Some(ColumnType::Any),
            _ => None,
        },
        _ => None,
    }
}

fn combine(rest: &[Expr]) -> Option<Json> {
    let [columns, combiner, name] = rest else {
        return None;
    };
    let (f, args) = call(combiner)?;
    if f != "Combiner.CombineTextByDelimiter" {
        return None;
    }
    Some(
        json!({"kind": "merge_columns", "columns": texts(columns)?, "delimiter": text(args.first()?)?,
        "name": text(name)?, "add": false}),
    )
}

/// A column operation that takes a value: (op, column read, its values `{text|count|start|number}`).
fn column_op(body: &Expr) -> Option<(&'static str, String, Json)> {
    if let Expr::Binary(op, a, b) = body {
        let (x, n) = (field(a), number(b));
        let numeric = |name: &'static str| Some((name, x.clone()?, json!({"number": n?})));
        return match op {
            BinOp::Add => numeric("add"),
            BinOp::Sub => numeric("subtract"),
            BinOp::Mul => numeric("multiply"),
            BinOp::Div => numeric("divide"),
            BinOp::Concat => {
                let mut parts = Vec::new();
                concat(body, &mut parts);
                let [a, b] = parts.as_slice() else { return None };
                match (text(a), field(a), text(b), field(b)) {
                    (Some(p), _, _, Some(c)) => Some(("prefix", c, json!({"text": p}))),
                    (_, Some(c), Some(s), _) => Some(("suffix", c, json!({"text": s}))),
                    _ => None,
                }
            }
            _ => None,
        };
    }
    let (f, args) = call(body)?;
    let column = field(args.first()?)?;
    let v = match (f, args.get(1..)?) {
        ("Text.Start", [n]) => ("first_chars", json!({"count": count(n)?})),
        ("Text.End", [n]) => ("last_chars", json!({"count": count(n)?})),
        ("Text.Middle", [s, n]) => ("text_range", json!({"start": count(s)?, "count": count(n)?})),
        ("Text.BeforeDelimiter", [d]) => ("before_delimiter", json!({"text": text(d)?})),
        ("Text.AfterDelimiter", [d]) => ("after_delimiter", json!({"text": text(d)?})),
        ("Number.Round", [d]) => ("round", json!({"count": count(d)?})),
        ("Text.BetweenDelimiters", [s, e]) => {
            ("between_delimiters", json!({"text": text(s)?, "end": text(e)?}))
        }
        ("Number.IntegerDivide", [n]) => ("integer_divide", json!({"number": number(n)?})),
        ("Number.Mod", [n]) => ("modulo", json!({"number": number(n)?})),
        ("Number.Power", [n]) => ("power", json!({"number": number(n)?})),
        _ => return None,
    };
    Some((v.0, column, v.1))
}

/// `Table.TransformColumns(prev, {{"C", each …, type}, …})` of one operation that takes a value.
fn transform_columns(rest: &[Expr]) -> Option<Json> {
    let [items] = rest else { return None };
    let mut columns = Vec::new();
    let mut found: Option<(&'static str, Json)> = None;
    for it in list(items)? {
        let parts = list(it)?;
        let c = text(parts.first()?)?;
        let body = each(parts.get(1)?)?;
        // the operation reads `_`: read it as a field of `_` named after the column
        let (op, _, v) = column_op(&rename_underscore(body)?)?;
        if found.as_ref().is_some_and(|(o, x)| *o != op || x != &v) {
            return None;
        }
        found = Some((op, v));
        columns.push(c);
    }
    let (op, mut v) = found?;
    v["kind"] = json!("column_op");
    v["op"] = json!(op);
    v["columns"] = json!(columns);
    v["add"] = json!(false);
    Some(v)
}

/// `body` with the bare `_` written as `[_]` (one level: the shapes of [`column_op`]).
fn rename_underscore(body: &Expr) -> Option<Expr> {
    let bare = |e: &Expr| -> Option<Expr> {
        match e {
            Expr::Ident(n) if &**n == "_" => {
                Some(Expr::Field(Box::new(Expr::Ident("_".into())), "_".into(), false))
            }
            Expr::Const(v) => Some(Expr::Const(v.clone())),
            Expr::Unary(UnOp::Neg, x) => match &**x {
                Expr::Const(v) => Some(Expr::Unary(UnOp::Neg, Box::new(Expr::Const(v.clone())))),
                _ => None,
            },
            _ => None,
        }
    };
    match body {
        Expr::Binary(op, a, b) => Some(Expr::Binary(*op, Box::new(bare(a)?), Box::new(bare(b)?))),
        Expr::Call(f, args) => Some(Expr::Call(
            Box::new(Expr::Ident(ident(f)?.into())),
            args.iter().map(bare).collect::<Option<_>>()?,
        )),
        other => bare(other),
    }
}
