//! ClickHouse SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation
//! (ClickHouse documentation, *SQL Reference*: syntax, `SELECT`, functions, `system` tables).
//!
//! Where it differs from the PostgreSQL dialect the other connectors share (docs/formats/clickhouse.md):
//!
//! - names are quoted with backticks, a backtick or backslash inside escaped with a backslash
//!   (ClickHouse reads escape sequences inside quoted names);
//! - a text constant is `'…'` with `\` and `'` escaped by a backslash and a NUL character
//!   written `\0`; texts compare byte by byte (ClickHouse's `String` has no collation), as M's
//!   ordinal comparison, so no `COLLATE` is written;
//! - a date is `toDate32('yyyy-mm-dd')` (years 1900–2299, the `Date32` range; others are refused);
//! - sorts write `NULLS FIRST` ascending and `NULLS LAST` descending, M's order (ClickHouse puts
//!   nulls last both ways by default);
//! - whole numbers are cast with `CAST(… AS Int64)`, doubles `Float64`, exact decimals stay
//!   `Decimal`;
//! - a decimal literal such as `0.0001` is a `Float64` in ClickHouse (*Syntax*, numeric
//!   literals), and arithmetic between a `Decimal` and a float is refused (*Data types*,
//!   `Decimal`: operations and result type), so DAX's Currency rounding
//!   ([`RowExpr::Round`](bicraft_data::connect::RowExpr::Round), half away from zero in exact
//!   steps of `Float64`) multiplies its `Int64` count of ten-thousandths by
//!   `toDecimal128('0.0001', 4)` (*Type conversion functions*, `toDecimal128` of a string:
//!   exact). An integer by a `Decimal128` is a `Decimal128` of the decimal's scale,
//!   so the product is that exact decimal of scale 4; `Decimal128(4)` holds every 64-bit count of
//!   ten-thousandths, and a `Decimal` overflow is an error, never a wrap (*Decimal*: overflow
//!   checks). The `CAST(… AS Int64)` of the rounded double truncates and wraps out of range
//!   (*Type conversion functions*, `toInt64`): it is exact below 2^52 ten-thousandths, and the
//!   engine's guard counts the rows past that in the same query and reads the rows instead, so
//!   a wrapped value is never used;
//! - function names are case-sensitive in ClickHouse except SQL-standard keywords (*Syntax*,
//!   keywords: "all other keywords (including functions names) are case-sensitive"), and the
//!   pages of `count`, `sum`, `min`, `max`, `coalesce`, `nullIf`, `sign`, `floor` and `abs`
//!   list no other spelling, so each is written as documented ([`function`]); `CAST` and
//!   `CASE WHEN … END` are SQL-standard keywords;
//! - each request sets `join_use_nulls = 1` (a left join's missing row gives `NULL`s, not the
//!   column type's default) and `prefer_column_name_to_alias = 1` (an aggregate named like a
//!   column does not hide the column in `WHERE`), in [`SETTINGS`].
//!
//! Role: write sql

use bicraft_data::connect::{
    AggFn, Grouping, ListFn, Literal, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};
#[cfg(test)]
use bicraft_data::connect::{CmpOp, Pred, RowExpr};
use bicraft_data::sql_text::{self, Dialect, find_column};

/// A SQL function's name (`COALESCE`, `SUM`, …) as ClickHouse documents it: its function names
/// are case-sensitive.
pub fn function(name: &'static str) -> &'static str {
    match name {
        "COALESCE" => "coalesce",
        "NULLIF" => "nullIf",
        "SIGN" => "sign",
        "FLOOR" => "floor",
        "ABS" => "abs",
        "SUM" => "sum",
        "MIN" => "min",
        "MAX" => "max",
        "COUNT" => "count",
        other => other,
    }
}

/// The settings every request sends (as URL parameters), so the folded SQL means what M does.
pub const SETTINGS: &[(&str, &str)] = &[
    ("join_use_nulls", "1"),
    ("prefer_column_name_to_alias", "1"),
    ("output_format_json_quote_64bit_integers", "1"),
    ("output_format_json_quote_decimals", "1"),
    ("output_format_json_quote_denormals", "1"),
];

/// The text inside quotes, `\`, `quote` and control characters escaped with a backslash.
fn escaped(t: &str, quote: char) -> String {
    let mut out = String::with_capacity(t.len() + 2);
    for c in t.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\0' => out.push_str("\\0"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

/// `` `name` ``.
pub fn ident(name: &str) -> String {
    format!("`{}`", escaped(name, '`'))
}

/// `` `a`.`b` ``.
pub fn path(names: &[&str]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

/// `'text'`.
pub fn text_literal(t: &str) -> Result<String, String> {
    Ok(format!("'{}'", escaped(t, '\'')))
}

fn literal(v: &Literal) -> Result<String, String> {
    Ok(match v {
        Literal::Logical(b) => if *b { "true" } else { "false" }.to_string(),
        Literal::Int(n) => n.to_string(),
        Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
        Literal::Text(t) => text_literal(t)?,
        Literal::Date { year, month, day } => {
            if !(1900..=2299).contains(year) {
                return Err(format!(
                    "the year {year} is outside ClickHouse's dates (1900–2299)"
                ));
            }
            format!("toDate32('{year:04}-{month:02}-{day:02}')")
        }
    })
}

/// The dialect of [`sql_text`].
struct ClickHouse;

impl Dialect for ClickHouse {
    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        literal(v)
    }

    fn never(&self) -> &'static str {
        "1 = 0"
    }
}

/// `SELECT … FROM table [LEFT JOIN …] [WHERE …] [ORDER BY …] [LIMIT n]` over `table` (a quoted
/// name) whose columns are `columns`; `joined` holds each joined table's quoted name and
/// columns, in the order of [`RemoteQuery::joins`].
pub fn select(
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
) -> Result<String, String> {
    sql_text::select_limit(
        &mut ClickHouse,
        q,
        table,
        columns,
        joined,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |d, g, from, all| grouped(d, q, g, from, all),
    )
}

/// `SELECT keys, aggregates FROM table [WHERE …] GROUP BY keys`: sums of whole numbers are
/// `Int64` (ClickHouse sums every signed width so); without keys, `HAVING count(*) > 0` (no row
/// for no rows, as M). A row expression with a double among its parts casts every column to
/// `Float64`; otherwise its whole numbers are cast to `Int64` and its decimals stay exact (a
/// Currency rounding's too: `Decimal128` of scale 4).
fn grouped(
    d: &mut ClickHouse,
    q: &RemoteQuery,
    g: &Grouping,
    table: &str,
    columns: &[RemoteColumn],
) -> Result<String, String> {
    let mut items: Vec<String> = Vec::new();
    for k in &g.keys {
        items.push(ident(&find_column(columns, k)?.name));
    }
    for a in &g.aggregates {
        let e = match &a.function {
            AggFn::Sum(c) => {
                let c = find_column(columns, c)?;
                if matches!(
                    c.ty,
                    RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64
                ) {
                    format!("CAST(sum({}) AS Int64)", ident(&c.name))
                } else {
                    format!("sum({})", ident(&c.name))
                }
            }
            AggFn::Min(c) => format!("min({})", ident(&find_column(columns, c)?.name)),
            AggFn::Max(c) => format!("max({})", ident(&find_column(columns, c)?.name)),
            AggFn::Count(c) => format!("count({})", ident(&find_column(columns, c)?.name)),
            AggFn::Rows => "count(*)".to_string(),
            AggFn::Row(f, e) => {
                let kind = e
                    .kind(&|c| columns.iter().find(|x| x.name == c).map(|x| x.ty))
                    .ok_or("a row expression the source would not compute as the model does")?;
                let value = |c: &str, ty: RemoteType, kind: RowKind| match (kind, ty) {
                    (RowKind::Double, _) => format!("CAST({} AS Float64)", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS Int64)", ident(c)),
                };
                let real = |x: f64| format!("CAST({x:e} AS Float64)");
                let int = |n: i64| format!("CAST({n} AS Int64)");
                let units = |e: &str| format!("CAST(CAST(({e}) * 10000 AS Int64) AS Float64)");
                let whole = |e: &str| format!("CAST({e} AS Int64)");
                let w = RowSql {
                    ident: &ident,
                    value: &value,
                    real: &real,
                    double_product: "",
                    units: &units,
                    whole: &whole,
                    ten_thousandth: "toDecimal128('0.0001', 4)",
                    function: &function,
                    text: &text_literal,
                    text_column: &|c: &RemoteColumn| ident(&c.name),
                };
                let e = format!("{}({})", function(f.sql()), e.sql_typed(kind, columns, &w, &int)?);
                if kind == RowKind::Whole && *f == ListFn::Sum {
                    format!("CAST({e} AS Int64)")
                } else {
                    e
                }
            }
        };
        items.push(format!("{e} AS {}", ident(&a.name)));
    }
    sql_text::grouped(d, q, &g.keys, columns, table, items, "count(*)")
}

/// The statement whose answer gives a table's columns, without rows.
pub fn columns(table: &str) -> String {
    format!("SELECT * FROM {table} LIMIT 0")
}

/// The databases, without ClickHouse's own (`system`, `INFORMATION_SCHEMA`).
pub const DATABASES: &str = "SELECT name FROM system.databases \
     WHERE name NOT IN ('system', 'INFORMATION_SCHEMA', 'information_schema') ORDER BY name";

/// The tables of `database` (not the session's temporary ones): name and engine.
pub fn tables(database: &str) -> Result<String, String> {
    Ok(format!(
        "SELECT name, engine FROM system.tables WHERE database = {} AND NOT is_temporary ORDER BY name",
        text_literal(database)?
    ))
}

/// Whether a table engine is a view's (`View`, `MaterializedView`, `LiveView`, `WindowView`).
pub fn is_view(engine: &str) -> bool {
    engine.ends_with("View")
}

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_data::connect::{Aggregate, Join, JoinKey, SortKey};

    fn col(name: &str, ty: RemoteType) -> RemoteColumn {
        RemoteColumn {
            name: name.into(),
            ty,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        }
    }

    fn cols() -> Vec<RemoteColumn> {
        vec![
            col("ID", RemoteType::Int32),
            col("na`me", RemoteType::Text),
            col("DAY", RemoteType::Date),
            col("AMOUNT", RemoteType::Decimal),
        ]
    }

    #[test]
    fn selects_fold_filters_sorts_and_limits() {
        let q = RemoteQuery {
            columns: Some(vec!["DAY".into(), "ID".into()]),
            filter: vec![
                Pred::Compare {
                    column: "ID".into(),
                    op: CmpOp::Ne,
                    value: Literal::Int(-3),
                },
                Pred::Compare {
                    column: "DAY".into(),
                    op: CmpOp::Ge,
                    value: Literal::Date {
                        year: 2026,
                        month: 1,
                        day: 2,
                    },
                },
                Pred::In {
                    column: "na`me".into(),
                    values: vec![Literal::Text("O'B\\\0".into())],
                },
                Pred::In {
                    column: "ID".into(),
                    values: vec![],
                },
            ],
            sort: vec![
                SortKey {
                    column: "DAY".into(),
                    descending: true,
                },
                SortKey {
                    column: "ID".into(),
                    descending: false,
                },
            ],
            limit: Some(10),
            ..Default::default()
        };
        assert_eq!(
            select(&q, "`s`.`t`", &cols(), &[]).unwrap(),
            "SELECT `DAY`, `ID` FROM `s`.`t` WHERE (`ID` <> -3 OR `ID` IS NULL) \
             AND `DAY` >= toDate32('2026-01-02') AND `na\\`me` IN ('O\\'B\\\\\\0') AND 1 = 0 \
             ORDER BY `DAY` DESC NULLS LAST, `ID` ASC NULLS FIRST LIMIT 10"
        );
        let ancient = RemoteQuery {
            filter: vec![Pred::Compare {
                column: "DAY".into(),
                op: CmpOp::Eq,
                value: Literal::Date {
                    year: 1899,
                    month: 12,
                    day: 31,
                },
            }],
            ..Default::default()
        };
        assert!(select(&ancient, "t", &cols(), &[]).is_err());
        assert_eq!(path(&["a`", "b"]), "`a\\``.`b`");
        assert!(tables("x'y").unwrap().contains("'x\\'y'"));
        assert!(is_view("MaterializedView") && !is_view("MergeTree"));
    }

    #[test]
    fn groups_joins_and_rounding() {
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        let q = RemoteQuery {
            group: Some(Grouping {
                keys: vec!["CNAME".into()],
                aggregates: vec![
                    agg("s", AggFn::Sum("ID".into())),
                    agg("a", AggFn::Sum("AMOUNT".into())),
                    agg("n", AggFn::Count("ID".into())),
                    agg("r", AggFn::Rows),
                ],
            }),
            joins: vec![Join {
                table: vec!["s".into(), "c".into()],
                filter: vec![Pred::NotNull("CID".into())],
                keys: vec![JoinKey {
                    left: "ID".into(),
                    right: "CID".into(),
                    alias: "bicraft_join0_key0".into(),
                    collation: None,
                    upper: None,
                }],
                columns: vec![("NAME".into(), "CNAME".into())],
            }],
            ..Default::default()
        };
        let c = vec![col("CID", RemoteType::Int32), col("NAME", RemoteType::Text)];
        assert_eq!(
            select(&q, "`s`.`t`", &cols(), &[("`s`.`c`".into(), c)]).unwrap(),
            "SELECT `CNAME`, CAST(sum(`ID`) AS Int64) AS `s`, sum(`AMOUNT`) AS `a`, count(`ID`) AS `n`, \
             count(*) AS `r` FROM `s`.`t` LEFT JOIN (SELECT `CID` AS `bicraft_join0_key0`, `NAME` AS \
             `CNAME` FROM `s`.`c` WHERE `CID` IS NOT NULL) AS `bicraft_join0` ON `ID` = \
             `bicraft_join0_key0` GROUP BY `CNAME`"
        );
        let round = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: vec![agg(
                    "x",
                    AggFn::Row(
                        ListFn::Sum,
                        RowExpr::Round(Box::new(RowExpr::Units(Box::new(RowExpr::Column(
                            "AMOUNT".into(),
                        ))))),
                    ),
                )],
            }),
            ..Default::default()
        };
        // DAX's Currency rounding: the rounded double's whole number of ten-thousandths, cast
        // to `Int64`, by the exact `Decimal128` 0.0001, never by the `Float64` literal `0.0001`
        let sql = select(&round, "t", &cols(), &[]).unwrap();
        let units = "CAST(CAST((`AMOUNT`) * 10000 AS Int64) AS Float64)";
        let tail = " AS Int64) * toDecimal128('0.0001', 4))";
        assert!(sql.contains(&format!("floor(abs({units}))")), "{sql}");
        assert!(sql.contains(tail), "{sql}");
        assert!(!sql.contains("* 0.0001"), "{sql}");
        assert!(sql.find(units) < sql.find(tail), "{sql}");
    }
}
