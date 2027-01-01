//! An expression of the catalog written back as SQL (docs/formats/duckdb.md, *Generated columns*): DuckDB keeps the
//! expression of a generated column as a tree, which this prints for a SQL evaluator to compute.
//!
//! Role: format sql duckdb
//!
//! What it does not print is an error naming it: nothing is written that would compute another value.

use crate::serial::{Node, path_names};
use crate::value::{Type, ty_of};

/// The deepest tree printed.
const MAX_DEPTH: usize = 64;

type Printed = Result<String, String>;

/// The SQL of the expression `e`, or what of it is not printed.
pub(crate) fn sql(e: &Node) -> Printed {
    print(e, 0)
}

/// A name in double quotes.
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn print(e: &Node, depth: usize) -> Printed {
    if depth > MAX_DEPTH {
        return Err("an expression nested too deeply".into());
    }
    let child = |n: &Node| print(n, depth + 1);
    let field = |id: u16| e.field(id).filter(|n| !n.is_null());
    let need = |id: u16| field(id).ok_or_else(|| "an expression without one of its parts".to_string());
    let list = |id: u16| {
        e.fl(id)
            .iter()
            .map(child)
            .collect::<Result<Vec<String>, String>>()
    };
    let kind = e.fu(101);
    // (`ExpressionClass`, then `ExpressionType`)
    match e.fu(100) {
        2 => {
            let mut out = "CASE".to_string();
            for when in e.fl(200) {
                let part = |id| when.field(id).ok_or("a CASE without one of its parts").map(child);
                out.push_str(&format!(" WHEN {} THEN {}", part(100)??, part(101)??));
            }
            if let Some(other) = field(201) {
                out.push_str(&format!(" ELSE {}", child(other)?));
            }
            out.push_str(" END");
            Ok(out)
        }
        3 => {
            if e.fb(202) {
                return Err("TRY_CAST".into());
            }
            let to = match field(203) {
                Some(ty) => named_type(ty)?,
                None => cast_type(need(201)?)?,
            };
            Ok(format!("CAST({} AS {to})", child(need(200)?)?))
        }
        // (a column may be written with its table's name: there is one table)
        4 => match e.fl(200).last().and_then(Node::str) {
            Some(name) => Ok(quoted(&name)),
            None => Err("a column without its name".into()),
        },
        5 => {
            let op = match kind {
                25 => "=",
                26 => "<>",
                27 => "<",
                28 => ">",
                29 => "<=",
                30 => ">=",
                _ => return Err("IS DISTINCT FROM".into()),
            };
            Ok(format!("({} {op} {})", child(need(200)?)?, child(need(201)?)?))
        }
        6 => {
            let parts = list(200)?;
            let op = if kind == 50 { " AND " } else { " OR " };
            Ok(format!("({})", parts.join(op)))
        }
        7 => constant(e),
        9 => function(e, depth),
        10 => {
            let parts = list(200)?;
            Ok(match (kind, parts.as_slice()) {
                (13, [x]) => format!("(NOT {x})"),
                (14, [x]) => format!("({x} IS NULL)"),
                (15, [x]) => format!("({x} IS NOT NULL)"),
                (35, [x, of @ ..]) if !of.is_empty() => format!("({x} IN ({}))", of.join(", ")),
                (36, [x, of @ ..]) if !of.is_empty() => format!("({x} NOT IN ({}))", of.join(", ")),
                (151, [a, b]) => format!("nullif({a}, {b})"),
                (152, [_, ..]) => format!("coalesce({})", parts.join(", ")),
                _ => return Err(format!("the operator {kind}")),
            })
        }
        13 => Err("a subquery".into()),
        14 => Err("a window function".into()),
        16 => Err("COLLATE".into()),
        19 => {
            let not = if kind == 39 { " NOT" } else { "" };
            let [x, low, high] = [child(need(200)?)?, child(need(201)?)?, child(need(202)?)?];
            Ok(format!("({x}{not} BETWEEN {low} AND {high})"))
        }
        other => Err(format!("an expression of class {other}")),
    }
}

/// The types a cast is printed to: those whose name says all of them.
fn cast_type(ty: &Node) -> Printed {
    let ty = ty_of(ty).ty;
    match &ty {
        Type::Unsupported(name) => Err(format!("a cast to {name}")),
        Type::Enum(_)
        | Type::List(_)
        | Type::Array(..)
        | Type::Struct(_)
        | Type::Map(..)
        | Type::Variant
        | Type::Union(_) => Err("a cast to a nested type".into()),
        ty => Ok(ty.name()),
    }
}

/// A type written as an expression (DuckDB 2.0): its name and its numbers.
fn named_type(ty: &Node) -> Printed {
    let name = match ty.field(204).map(|p| p.fl(100)) {
        Some(path) if !path.is_empty() => path_names(path).1,
        _ => ty.fs(202),
    };
    if ty.fu(100) != 21 || name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err("a cast to a type of another kind".into());
    }
    let args: Result<Vec<String>, String> = ty.fl(203).iter().map(|a| print(a, MAX_DEPTH)).collect();
    let args = args?;
    Ok(if args.is_empty() {
        name
    } else {
        format!("{name}({})", args.join(", "))
    })
}

fn constant(e: &Node) -> Printed {
    // since DuckDB 2.0: its text, as it was written (`LiteralKind`)
    if let Some(literal) = e.field(201).filter(|l| !l.is_null()) {
        let text = literal.fs(101);
        return match literal.fu(100) {
            1 => Ok("NULL".into()),
            2 => Ok(text.to_ascii_uppercase()),
            3 | 4 if text.parse::<f64>().is_ok() => match text.strip_prefix('-') {
                Some(text) => Ok(format!("(-{text})")),
                None => Ok(text),
            },
            5 => Ok(format!("'{}'", text.replace('\'', "''"))),
            _ => Err(format!("the constant {text}")),
        };
    }
    let Some(value) = e.field(200) else {
        return Err("a constant without its value".into());
    };
    if value.fb(101) {
        return Ok("NULL".into());
    }
    let ty = value.field(100).map(ty_of).map(|t| t.ty);
    let held = value.field(102);
    let whole = held.and_then(|n| match n {
        Node::I(i) => Some(i128::from(*i)),
        Node::U(u) => Some(i128::from(*u)),
        Node::Hi(i) => Some(*i),
        _ => None,
    });
    // (a negative number in parentheses: `a - -1`)
    let signed = |negative: bool, text: String| if negative { format!("(-{text})") } else { text };
    Ok(match (ty, held, whole) {
        (Some(Type::Boolean), Some(Node::B(b)), _) => if *b { "TRUE" } else { "FALSE" }.into(),
        (Some(Type::Varchar), Some(Node::S(_)), _) => {
            format!("'{}'", value.fs(102).replace('\'', "''"))
        }
        (Some(Type::Decimal { scale, .. }), _, Some(i)) => {
            let digits = format!("{:0>width$}", i.unsigned_abs(), width = usize::from(scale) + 1);
            let (ones, rest) = digits.split_at(digits.len().saturating_sub(usize::from(scale)));
            signed(
                i < 0,
                if rest.is_empty() {
                    ones.into()
                } else {
                    format!("{ones}.{rest}")
                },
            )
        }
        (
            Some(
                Type::TinyInt
                | Type::SmallInt
                | Type::Integer
                | Type::BigInt
                | Type::HugeInt
                | Type::UTinyInt
                | Type::USmallInt
                | Type::UInteger
                | Type::UBigInt,
            ),
            _,
            Some(i),
        ) => signed(i < 0, i.unsigned_abs().to_string()),
        (Some(Type::Double), Some(Node::F(x)), _) if x.is_finite() => {
            signed(*x < 0.0, format!("{:e}", x.abs()))
        }
        (ty, ..) => {
            let name = ty.map_or_else(|| "an unknown type".into(), |t| t.name());
            return Err(format!("a constant of {name}"));
        }
    })
}

/// The name of a function call.
fn name_of(e: &Node) -> String {
    match e.field(210).map(|p| p.fl(100)) {
        Some(path) if !path.is_empty() => path_names(path).1,
        _ => e.fs(200),
    }
}

/// Its arguments, since DuckDB 2.0 each in an object of its own.
fn arguments(e: &Node) -> Vec<&Node> {
    match e.fl(209) {
        [] => e.fl(202).iter().collect(),
        named => named.iter().filter_map(|a| a.field(101)).collect(),
    }
}

/// A function call, an operator of two sides among them.
fn function(e: &Node, depth: usize) -> Printed {
    let name = name_of(e);
    let given = |id: u16| e.field(id).is_some_and(|n| !n.is_null());
    let ordered = e.field(204).is_some_and(|o| !o.fl(200).is_empty());
    if given(203) || ordered || e.fb(205) {
        return Err(format!("the aggregate {name}"));
    }
    // (since DuckDB 2.0 each argument may have a name)
    let named = e.fl(209);
    if named.iter().any(|a| !a.fs(100).is_empty()) {
        return Err(format!("a named argument of {name}"));
    }
    let args = arguments(e);
    // `INTERVAL n unit`, which DuckDB keeps as the function that makes it
    if let (Some(unit), [amount]) = (name.strip_prefix("to_").and_then(unit), args.as_slice()) {
        return Ok(format!("INTERVAL ({}) {unit}", print(uncast(amount), depth + 1)?));
    }
    let printed: Result<Vec<String>, String> = args.iter().map(|a| print(a, depth + 1)).collect();
    let printed = printed?;
    let operator = !name.is_empty() && !name.bytes().any(|b| b.is_ascii_alphanumeric() || b == b'_');
    match (operator, printed.as_slice()) {
        (true, [x]) if matches!(name.as_str(), "-" | "+") => Ok(format!("({name}{x})")),
        (true, [a, b]) => {
            let op = match name.as_str() {
                "~~" => "LIKE",
                "!~~" => "NOT LIKE",
                "~~*" => "ILIKE",
                "!~~*" => "NOT ILIKE",
                "+" | "-" | "*" | "/" | "//" | "%" | "||" => name.as_str(),
                _ => return Err(format!("the operator {name}")),
            };
            Ok(format!("({a} {op} {b})"))
        }
        (true, _) => Err(format!("the operator {name}")),
        (false, args) if name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') => {
            Ok(format!("{name}({})", args.join(", ")))
        }
        _ => Err(format!("the function {name}")),
    }
}

/// The unit of `to_units`.
fn unit(function: &str) -> Option<&'static str> {
    Some(match function {
        "years" => "YEAR",
        "quarters" => "QUARTER",
        "months" => "MONTH",
        "weeks" => "WEEK",
        "days" => "DAY",
        "hours" => "HOUR",
        "minutes" => "MINUTE",
        "seconds" => "SECOND",
        "milliseconds" => "MILLISECOND",
        "microseconds" => "MICROSECOND",
        _ => return None,
    })
}

/// The amount of `INTERVAL n unit`, which DuckDB casts to a number, and for most units cuts to a whole one, before the
/// functions of [`unit`]; any other argument as it is.
fn uncast(e: &Node) -> &Node {
    let cast = |e: &'_ Node| (e.fu(100) == 3).then_some(());
    let whole = || {
        cast(e)?;
        let cut = e.field(200)?;
        let args = arguments(cut);
        let [x] = args.as_slice() else { return None };
        (cut.fu(100) == 9 && name_of(cut) == "trunc").then_some(())?;
        cast(x)?;
        x.field(200)
    };
    let real = || {
        cast(e)?;
        let to = match e.field(203).filter(|t| !t.is_null()) {
            Some(ty) => named_type(ty),
            None => cast_type(e.field(201)?),
        };
        to.is_ok_and(|to| to.eq_ignore_ascii_case("DOUBLE"))
            .then_some(())?;
        e.field(200)
    };
    whole().or_else(real).unwrap_or(e)
}
