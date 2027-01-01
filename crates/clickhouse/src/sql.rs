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

/// An error in the middle of an answer ends it as text, not as one more row of its format, which a column of texts would
/// take for a value (a setting of ClickHouse 23.9 and later, on by default up to 25.10).
pub const ERRORS_APART: &str = "http_write_exception_in_output_format";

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

/// Whether a date of the year `year` is one of ClickHouse's (`Date32`): one outside is written
/// as the nearest it holds, so a comparison with it does not fold.
pub fn holds_date(year: i32) -> bool {
    (1900..=2299).contains(&year)
}

fn literal(v: &Literal) -> Result<String, String> {
    Ok(match v {
        Literal::Logical(b) => if *b { "true" } else { "false" }.to_string(),
        Literal::Int(n) => n.to_string(),
        Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) | Literal::Fraction { .. } => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
        Literal::Text(t) => text_literal(t)?,
        Literal::Date { year, month, day } => {
            if !holds_date(*year) {
                return Err(format!(
                    "the year {year} is outside ClickHouse's dates (1900–2299)"
                ));
            }
            format!("toDate32('{year:04}-{month:02}-{day:02}')")
        }
    })
}

/// The dialect of [`sql_text`], which writes some conditions by the column's type (observed on
/// ClickHouse 26.12 on 2026-12-23, beside its documentation):
///
/// - `NULLS FIRST` and `NULLS LAST` place `NaN` with the nulls (*ORDER BY Clause*, "Sorting of
///   Special Values"), where M puts it after every number: a sort by a column that may hold it
///   sorts first by whether it does. `max` passes `NaN` over, where M's `List.Max` gives it;
/// - a `Decimal` compared with a whole number its type does not hold fails (code 407), and a list with such a
///   constant does (code 69); which ones it holds goes by its scale, 21,474,836 at most in a `Decimal(9, 2)` (25.8,
///   2027-01-01): a constant is a `Decimal256`, and so is the column beside a list;
/// - `-0.0` is not `0.0` to a list nor to a group, and `min` may give `NaN` among numbers, where M's `List.Min` does not
///   (25.8, 2027-01-01).
#[derive(Default)]
struct ClickHouse {
    /// The columns in scope that may hold `NaN` (`Float64`).
    may_be_nan: Vec<String>,
    /// Those of the type `Decimal`, or `UInt64`, read as one.
    decimals: Vec<String>,
}

/// The decimal `x` in the widest type, 38 of its 76 digits after the point.
fn wide_decimal(x: &str) -> String {
    format!("toDecimal256({x}, 38)")
}

/// The double `column` with one zero.
fn one_zero(column: &str) -> String {
    format!("({} + 0.)", ident(column))
}

impl ClickHouse {
    fn decimal(&self, column: &str) -> bool {
        self.decimals.iter().any(|c| c == column)
    }

    fn double(&self, column: &str) -> bool {
        self.may_be_nan.iter().any(|c| c == column)
    }
}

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

    fn compared(&mut self, column: &str, v: &Literal) -> Result<String, String> {
        match v {
            Literal::Int(n) if self.decimal(column) && *n != 0 => Ok(format!("toDecimal256({n}, 0)")),
            v => literal(v),
        }
    }

    /// (Equalities joined by `OR` would not do: the server makes a list of four or more.)
    fn one_of(&self, column: &str, operand: &str, constants: &[String]) -> String {
        let list = constants.join(", ");
        if self.decimal(column) {
            format!("{} IN ({list})", wide_decimal(operand))
        } else if self.double(column) && constants.iter().any(|c| c == "0") {
            // (a list tells the two zeros apart, an equality does not)
            format!("{} IN ({list})", one_zero(column))
        } else {
            format!("{operand} IN ({list})")
        }
    }

    fn joined_key(&self, key: String, ty: RemoteType) -> String {
        match ty {
            RemoteType::Double => format!("({key} + 0.)"),
            _ => key,
        }
    }

    /// A double with one zero: a group of `-0.0` is not that of `0.0` there (25.8, observed on 2027-01-01).
    fn grouped_as(&self, column: &str) -> Option<String> {
        self.double(column).then(|| one_zero(column))
    }

    fn scope(&mut self, columns: &[RemoteColumn]) {
        let of = |ty: RemoteType| {
            let of = columns.iter().filter(|c| c.ty == ty);
            of.map(|c| c.name.clone()).collect()
        };
        self.may_be_nan = of(RemoteType::Double);
        self.decimals = of(RemoteType::Decimal);
    }

    /// A decimal of 76 digits, 38 of them after the point: a join of two decimals of unlike scales is an
    /// error (code 407) where a value does not fit their common type.
    fn decimal_key(&self, key: String) -> String {
        wide_decimal(&key)
    }

    fn sort_key(&self, column: &str, _descending: bool, word: &str) -> String {
        let c = ident(column);
        if self.double(column) {
            format!("isNaN({c}) {word}, {c} {word}")
        } else {
            format!("{c} {word}")
        }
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
        &mut ClickHouse::default(),
        q,
        table,
        columns,
        joined,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |d, g, from, all| grouped(d, q, g, from, all),
    )
}

/// Makes a decimal of 76 digits of one, of the same scale: a sum of a `Decimal` or of a `UInt64` wraps
/// past the digits of its own type without an error (observed on ClickHouse 26.12, 2026-12-24).
const WIDE: &str = " * toDecimal256(1, 0)";

/// `whole`, or the largest 64-bit number when one of `near`, doubles it is computed from, is within a
/// quarter of a percent of 64 bits: ClickHouse's whole numbers wrap past them without an error, where
/// other sources fail or give that number (DirectQuery then reads the rows).
fn bounded(whole: &str, near: &[String]) -> String {
    let past: Vec<String> = near.iter().map(|x| format!("abs({x}) >= 9.2e18")).collect();
    format!(
        "CASE WHEN {} THEN CAST(9223372036854775807 AS Int64) ELSE {whole} END",
        past.join(" OR ")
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
        items.push(sql_text::key_item(d, find_column(columns, k)?));
    }
    for a in &g.aggregates {
        let e = match &a.function {
            AggFn::Sum(c) => {
                let c = find_column(columns, c)?;
                if q.wide_sums && c.ty == RemoteType::Int64 {
                    // a sum of `Int64` wraps past 64 bits without an error
                    format!("sum(CAST({} AS Nullable(Decimal(38, 0))))", ident(&c.name))
                } else if c.ty == RemoteType::Int64 {
                    let x = ident(&c.name);
                    let near = format!("sum(CAST({x} AS Nullable(Float64)))");
                    bounded(&format!("CAST(sum({x}) AS Nullable(Int64))"), &[near])
                } else if matches!(c.ty, RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32) {
                    format!("CAST(sum({}) AS Nullable(Int64))", ident(&c.name))
                } else if c.ty != RemoteType::Decimal {
                    format!("sum({})", ident(&c.name))
                } else {
                    format!("sum({}{WIDE})", ident(&c.name))
                }
            }
            AggFn::Min(c) => {
                let c = find_column(columns, c)?;
                let x = ident(&c.name);
                if c.ty == RemoteType::Double {
                    format!("coalesce(min(CASE WHEN isNaN({x}) THEN NULL ELSE {x} END), min({x}))")
                } else {
                    format!("min({x})")
                }
            }
            AggFn::Max(c) => {
                let c = find_column(columns, c)?;
                let x = ident(&c.name);
                if c.ty == RemoteType::Double {
                    format!("CASE WHEN max(isNaN({x})) = 1 THEN nan ELSE max({x}) END")
                } else {
                    format!("max({x})")
                }
            }
            // a count is a `UInt64`, which reads as a decimal
            AggFn::Count(c) => format!("CAST(count({}) AS Int64)", ident(&find_column(columns, c)?.name)),
            AggFn::Rows => "CAST(count(*) AS Int64)".to_string(),
            AggFn::Row(f, e) => {
                let kind = e
                    .kind(&|c| columns.iter().find(|x| x.name == c).map(|x| x.ty))
                    .ok_or("a row expression the source would not compute as the model does")?;
                // M computes whole numbers as doubles, which wrap nowhere
                let kind = if q.wide_sums && kind == RowKind::Whole {
                    RowKind::Double
                } else {
                    kind
                };
                let value = |c: &str, ty: RemoteType, kind: RowKind| match (kind, ty) {
                    (RowKind::Double, _) => format!("CAST({} AS Nullable(Float64))", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS Nullable(Int64))", ident(c)),
                };
                let real = |x: f64| format!("CAST({x:e} AS Float64)");
                let int = |n: i64| format!("CAST({n} AS Int64)");
                let units =
                    |e: &str| format!("CAST(CAST(({e}) * 10000 AS Nullable(Int64)) AS Nullable(Float64))");
                let whole = |e: &str| format!("CAST({e} AS Nullable(Int64))");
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
                    date: &literal,
                    date_column: &|c: &RemoteColumn| ident(&c.name),
                    nan: "",
                    wide_int: "Int256",
                    wide_decimal: "toDecimal256",
                };
                let wide = if kind == RowKind::Decimal && *f == ListFn::Sum {
                    WIDE
                } else {
                    ""
                };
                let own = e.sql_typed(kind, columns, &w, &int)?;
                let own = if wide.is_empty() {
                    own
                } else {
                    format!("({own}){wide}")
                };
                let own = format!("{}({own})", function(f.sql()));
                match f {
                    ListFn::Count => format!("CAST({own} AS Int64)"),
                    // a value of a row past 64 bits wraps too: the same in doubles says so
                    _ if kind == RowKind::Whole => {
                        let near = e.sql_typed(RowKind::Double, columns, &w, &int)?;
                        let own = format!("CAST({own} AS Nullable(Int64))");
                        bounded(&own, &[format!("sum({near})"), format!("max(abs({near}))")])
                    }
                    _ => own,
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
    use bicraft_data::connect::{Aggregate, Join, JoinKey, RowCond, SortKey};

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

    /// What a real server (26.12) answered otherwise than M over the same rows: `NaN` among the
    /// nulls of a sort, passed over by `max`; a decimal beside a constant its type does not hold.
    #[test]
    fn nan_and_decimals_are_read_as_m_reads_them() {
        let columns = vec![
            col("x", RemoteType::Double),
            col("m", RemoteType::Decimal),
            col("n", RemoteType::Int64),
        ];
        let compare = |c: &str, n: i64| Pred::Compare {
            column: c.into(),
            op: CmpOp::Lt,
            value: Literal::Int(n),
        };
        let one_of = |c: &str| Pred::In {
            column: c.into(),
            values: vec![Literal::Int(2), Literal::Int(8_999_999_999_999_999)],
        };
        let key = |c: &str, descending| SortKey {
            column: c.into(),
            descending,
        };
        let q = RemoteQuery {
            columns: Some(vec!["n".into()]),
            filter: vec![compare("m", 7), compare("m", 1 << 31), one_of("m"), one_of("n")],
            sort: vec![key("x", true), key("m", false)],
            ..Default::default()
        };
        assert_eq!(
            select(&q, "t", &columns, &[]).unwrap(),
            "SELECT `n` FROM t WHERE `m` < toDecimal256(7, 0) AND `m` < toDecimal256(2147483648, 0) AND \
             toDecimal256(`m`, 38) IN (toDecimal256(2, 0), toDecimal256(8999999999999999, 0)) AND `n` IN \
             (2, 8999999999999999) ORDER BY isNaN(`x`) DESC NULLS LAST, `x` DESC NULLS LAST, `m` ASC NULLS FIRST"
        );
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        let square = RowExpr::Mul(
            Box::new(RowExpr::Column("n".into())),
            Box::new(RowExpr::Column("n".into())),
        );
        let mut q = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: vec![
                    agg("hi", AggFn::Max("x".into())),
                    agg("s", AggFn::Sum("n".into())),
                    agg("p", AggFn::Row(ListFn::Sum, square)),
                ],
            }),
            wide_sums: true,
            ..Default::default()
        };
        assert_eq!(
            select(&q, "t", &columns, &[]).unwrap(),
            "SELECT CASE WHEN max(isNaN(`x`)) = 1 THEN nan ELSE max(`x`) END AS `hi`, sum(CAST(`n` AS \
             Nullable(Decimal(38, 0)))) AS `s`, sum(CAST(`n` AS Nullable(Float64)) * CAST(`n` AS \
             Nullable(Float64))) AS `p` FROM t HAVING count(*) > 0"
        );
        // the model's own sums (DirectQuery) are the 64-bit ones, or the bound past them
        q.wide_sums = false;
        let sql = select(&q, "t", &columns, &[]).unwrap();
        assert!(
            sql.contains(
                "nan ELSE max(`x`) END AS `hi`, CASE WHEN abs(sum(CAST(`n` AS Nullable(Float64)))) >= 9.2e18 \
                 THEN CAST(9223372036854775807 AS Int64) ELSE CAST(sum(`n`) AS Nullable(Int64)) END AS `s`"
            ),
            "{sql}"
        );
        // (a product that wraps may leave a sum far from the bound)
        assert!(
            sql.contains(" OR abs(max(abs(CAST(`n` AS Nullable(Float64)) * "),
            "{sql}"
        );
    }

    /// A condition's product of two 64-bit numbers is compared whole, not wrapped; a comparison
    /// that computes nothing is left as it is.
    #[test]
    fn a_condition_compares_the_products_64_bits_do_not_hold() {
        let columns = [col("a", RemoteType::Int64), col("b", RemoteType::Int64)];
        let c = |n: &str| RowExpr::Coalesce(Box::new(RowExpr::Column(n.into())), Box::new(RowExpr::Int(0)));
        let product = RowExpr::Mul(Box::new(c("a")), Box::new(c("b")));
        let sent = |cond: RowCond| {
            let q = RemoteQuery {
                group: Some(Grouping {
                    keys: vec![],
                    aggregates: vec![Aggregate {
                        name: "s".into(),
                        function: AggFn::Row(
                            ListFn::Sum,
                            RowExpr::Where(Box::new(cond), Box::new(RowExpr::Int(1))),
                        ),
                    }],
                }),
                ..Default::default()
            };
            select(&q, "t", &columns, &[]).unwrap()
        };
        let past = sent(RowCond::Compare(product.clone(), CmpOp::Gt, RowExpr::Int(5)));
        let wide = "coalesce(CAST(`a` AS Nullable(Int256)), CAST(0 AS Int256)) * coalesce(CAST(`b` AS Nullable(Int256)), \
                    CAST(0 AS Int256))";
        assert!(past.contains(&format!("{wide} > CAST(5 AS Int256)")), "{past}");
        let listed = sent(RowCond::In(product, vec![5, -6]));
        assert!(
            listed.contains(&format!(
                "({wide} = CAST(5 AS Int256) OR {wide} = CAST(-6 AS Int256))"
            )),
            "{listed}"
        );
        let plain = sent(RowCond::Compare(c("a"), CmpOp::Gt, RowExpr::Int(5)));
        assert!(!plain.contains("Int256"), "{plain}");
    }

    /// Decimals of unlike scales are joined in one type; whole numbers as they are.
    #[test]
    fn decimal_keys_are_joined_in_one_type() {
        let joined = |ty: RemoteType| {
            let key = JoinKey {
                left: "AMOUNT".into(),
                right: "R".into(),
                alias: "k".into(),
                collation: None,
                upper: None,
            };
            let q = RemoteQuery {
                joins: vec![Join {
                    table: vec!["r".into()],
                    filter: vec![],
                    keys: vec![key],
                    columns: vec![],
                }],
                ..Default::default()
            };
            let left = [col("AMOUNT", ty)];
            select(&q, "t", &left, &[("r".into(), vec![col("R", ty)])]).unwrap()
        };
        let sql = joined(RemoteType::Decimal);
        assert!(
            sql.contains("SELECT toDecimal256(`R`, 38) AS `k` FROM r"),
            "{sql}"
        );
        assert!(sql.contains("ON toDecimal256(`AMOUNT`, 38) = `k`"), "{sql}");
        let sql = joined(RemoteType::Int64);
        assert!(sql.contains("ON `AMOUNT` = `k`"), "{sql}");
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
            "SELECT `CNAME`, CAST(sum(`ID`) AS Nullable(Int64)) AS `s`, sum(`AMOUNT` * toDecimal256(1, 0)) AS `a`, CAST(count(`ID`) AS \
             Int64) AS `n`, CAST(count(*) AS Int64) AS `r` FROM `s`.`t` LEFT JOIN (SELECT `CID` AS `bicraft_join0_key0`, `NAME` AS \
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
        let units = "CAST(CAST((`AMOUNT`) * 10000 AS Nullable(Int64)) AS Nullable(Float64))";
        let tail = " AS Nullable(Int64)) * toDecimal128('0.0001', 4))";
        assert!(sql.contains(&format!("floor(abs({units}))")), "{sql}");
        assert!(sql.contains(tail), "{sql}");
        assert!(!sql.contains("* 0.0001"), "{sql}");
        assert!(sql.find(units) < sql.find(tail), "{sql}");
    }
}
