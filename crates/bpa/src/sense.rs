//! Findings of the default rules that say nothing true or useful of a Power BI model, left out.
//!
//! Role: filter error
//!
//! The default rule file is written for models of every kind and its expressions compare names and
//! format strings literally, so on a sound Power BI model some of its findings are wrong (a text
//! measure asked for a number format, the key of a date table taken for a foreign key) or ask for
//! what the file cannot hold (the members of a role, which are given in the Power BI service). The
//! rules stay as published; [`pointless`] is asked about each finding of a rule of the default file
//! (never of a caller's own rules), and `docs/formats/bpa.md` lists the cases.

use bicraft_dax::ast::Expr;
use bicraft_model::{Column, DataType, Measure, SemanticModel};

use crate::objects::{ModelView, Obj};

/// Deepest expression read; a division further down keeps the finding.
const MAX_DEPTH: usize = 64;

/// Whether the finding of the default rule `rule` on `o` is wrong or useless. `measure_type` gives
/// the type name of a measure (`Int64`, `String`…), `None` when it cannot be told.
pub(crate) fn pointless(
    view: &ModelView<'_>,
    rule: &str,
    o: Obj,
    measure_type: impl FnOnce() -> Option<String>,
) -> bool {
    match (rule, o) {
        // the members of a role are given in the service: a file without any says nothing
        ("REMOVE_ROLES_WITH_NO_MEMBERS", _) => !has_members(view.m),
        ("PROVIDE_FORMAT_STRING_FOR_MEASURES", Obj::Measure(..)) => {
            matches!(measure_type().as_deref(), Some("String" | "Boolean"))
        }
        ("INTEGER_FORMATTING", Obj::Measure(..)) => {
            measure(view, o).is_some_and(|x| {
                let format = x.format_string.as_deref().unwrap_or_default();
                // `0` is a choice: a year, a number of days
                thousands(format) || first_section(format).trim() == "0"
            }) || measure_type().is_some_and(|t| t != "Int64")
        }
        ("PERCENTAGE_FORMATTING", Obj::Measure(..)) => {
            measure(view, o).is_some_and(|x| percentage(x.format_string.as_deref().unwrap_or_default()))
        }
        ("USE_THE_DIVIDE_FUNCTION_FOR_DIVISION", _) => {
            let dax = match o {
                Obj::Measure(..) => measure(view, o).map(|x| x.expression.as_str()),
                Obj::Column(..) => column(view, o).and_then(|(_, c)| c.expression.as_deref()),
                _ => None,
            };
            dax.is_some_and(divides_by_constants)
        }
        ("HIDE_FOREIGN_KEYS", Obj::Column(..)) => {
            column(view, o).is_some_and(|(t, c)| !is_foreign_key(view.m, t, c))
        }
        // a date table is related by its date (Microsoft Learn, "Set and use date tables in Power BI
        // Desktop")
        ("RELATIONSHIP_COLUMNS_SHOULD_BE_OF_INTEGER_DATA_TYPE", Obj::Column(..)) => {
            column(view, o).is_some_and(|(_, c)| c.data_type == DataType::DateTime)
        }
        // the one format asked for is one country's: a format already chosen is as good
        ("DATECOLUMN_FORMATSTRING" | "MONTHCOLUMN_FORMATSTRING", Obj::Column(..)) => column(view, o)
            .is_some_and(|(_, c)| {
                c.format_string
                    .as_deref()
                    .is_some_and(|f| !f.trim().is_empty() && !f.eq_ignore_ascii_case("General Date"))
            }),
        _ => false,
    }
}

fn measure<'m>(view: &ModelView<'m>, o: Obj) -> Option<&'m Measure> {
    let Obj::Measure(t, x) = o else { return None };
    view.m.tables.get(t)?.measures.get(x)
}

/// The column `o` with the name of its table.
fn column<'m>(view: &ModelView<'m>, o: Obj) -> Option<(&'m str, &'m Column)> {
    let Obj::Column(t, c) = o else { return None };
    let t = view.m.tables.get(t)?;
    Some((t.name.as_str(), t.columns.get(c)?))
}

fn has_members(m: &SemanticModel) -> bool {
    m.roles.iter().any(|r| {
        r.extra
            .get("members")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|x| !x.is_empty())
    })
}

/// The first section of a format string without its literal texts.
fn first_section(format: &str) -> String {
    let mut out = String::new();
    let mut chars = format.chars();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' if !quoted => {
                chars.next();
            }
            '"' => quoted = !quoted,
            _ if quoted => {}
            ';' => break,
            c => out.push(c),
        }
    }
    out
}

/// Whether numbers are written with a thousands separator and no decimals, whatever stands beside
/// them (a unit, a currency).
fn thousands(format: &str) -> bool {
    let f = first_section(format);
    (f.contains("#,0") || f.contains("#,##0")) && !f.contains('.')
}

/// Whether a percentage always shows a digit: `0%`, `0.0%`, `#,0.00%`.
fn percentage(format: &str) -> bool {
    let f = first_section(format);
    f.split_once('%')
        .is_some_and(|(before, _)| before.trim_end().ends_with('0'))
}

/// Whether `t[c]` is on the many side of a relationship. The rule asks for the name only, which the
/// key on the other side has too.
fn is_foreign_key(m: &SemanticModel, t: &str, c: &Column) -> bool {
    let ends = |rt: &str, rc: &str| rt.eq_ignore_ascii_case(t) && rc.eq_ignore_ascii_case(&c.name);
    m.relationships.iter().any(|r| {
        (ends(&r.from_table, &r.from_column)
            && !r
                .from_cardinality
                .as_deref()
                .is_some_and(|x| x.eq_ignore_ascii_case("one")))
            || (ends(&r.to_table, &r.to_column)
                && r.to_cardinality
                    .as_deref()
                    .is_some_and(|x| x.eq_ignore_ascii_case("many")))
    })
}

/// Whether every division of `dax` is by a number written there that is not zero: none can fail.
fn divides_by_constants(dax: &str) -> bool {
    let (Some(e), _) = bicraft_dax::parse_expression(dax) else {
        return false;
    };
    constant_divisions(&e, MAX_DEPTH)
}

fn constant_divisions(e: &Expr, depth: usize) -> bool {
    let Some(left) = depth.checked_sub(1) else {
        return false;
    };
    let all = |items: &[Expr]| items.iter().all(|x| constant_divisions(x, left));
    match e {
        Expr::Call { args, .. } => args.iter().flatten().all(|x| constant_divisions(x, left)),
        Expr::Unary { operand, .. } => constant_divisions(operand, left),
        Expr::Binary { op, lhs, rhs, .. } => {
            (op != "/" || is_number(rhs)) && constant_divisions(lhs, left) && constant_divisions(rhs, left)
        }
        Expr::Chain { operands, ops, .. } => {
            all(operands)
                && ops
                    .iter()
                    .zip(operands.iter().skip(1))
                    .all(|(op, x)| *op != "/" || is_number(x))
        }
        Expr::TableCtor { rows: items, .. } | Expr::Tuple { items, .. } => all(items),
        Expr::Var { bindings, body, .. } => {
            bindings.iter().all(|b| constant_divisions(&b.value, left)) && constant_divisions(body, left)
        }
        Expr::Number { .. }
        | Expr::Str { .. }
        | Expr::Date { .. }
        | Expr::Bool { .. }
        | Expr::Name { .. }
        | Expr::Column { .. } => true,
    }
}

fn is_number(e: &Expr) -> bool {
    match e {
        Expr::Number { text, .. } => text.parse::<f64>().is_ok_and(|x| x != 0.0),
        Expr::Unary { operand, .. } => is_number(operand),
        _ => false,
    }
}
