//! GoogleSQL for the queries the evaluator folds ([`RemoteQuery`]) (Google's GoogleSQL
//! reference for BigQuery: lexical structure, query syntax, conversion and aggregate functions).
//!
//! Where it differs from the PostgreSQL dialect the other connectors share (docs/formats/bigquery.md):
//!
//! - names are quoted with backticks, each part of `project.dataset.table` on its own (a project
//!   id may hold `-`); a backtick, backslash or control character inside is escaped with a
//!   backslash, as quoted identifiers take the escape sequences of string literals;
//! - a text constant is `'…'` with `\` and `'` escaped by a backslash and control characters as
//!   `\uXXXX`; a `STRING` without a collation compares by its UTF-8 bytes, which is the order of
//!   code points, so no `COLLATE` is written (a column with a collation is not compared in SQL);
//! - a date is the literal `DATE 'yyyy-mm-dd'` (years 1–9999);
//! - sorts write `ASC NULLS FIRST` and `DESC NULLS LAST`, which is also BigQuery's default, M's
//!   order either way;
//! - every integer is an `INT64` and `SUM` of one is an `INT64` that fails on overflow (never
//!   wraps), so sums are not cast; doubles are `CAST(… AS FLOAT64)`, `NUMERIC` stays exact;
//! - a literal with a point, `0.0001`, is a `FLOAT64` in GoogleSQL, and a `NUMERIC` with a
//!   `FLOAT64` becomes a `FLOAT64`, so DAX's Currency rounding multiplies its `INT64` count of
//!   ten-thousandths by the exact `NUMERIC '0.0001'` literal (an `INT64` by a `NUMERIC` is a
//!   `NUMERIC`, exact at its 9 places); the `CAST(… AS INT64)` of the rounded double fails past
//!   2^63 rather than wrapping, and the engine's guard reads the rows past 2^52 anyway;
//! - a division is the shared `(1.0 * a / NULLIF(b, 0))`: GoogleSQL's `/` fails on a zero
//!   divisor, `NULLIF` makes it a `NULL` as DAX's blank; `SAFE_DIVIDE` would also hide an
//!   overflow, so it is not used;
//! - function names are case-insensitive, so the shared upper-case spellings stay.
//!
//! Role: write sql

use bicraft_data::connect::{
    AggFn, Grouping, Literal, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};
use bicraft_data::sql_text::{self, Dialect, find_column};

/// The text inside quotes, `\`, `quote` and control characters escaped.
fn escaped(t: &str, quote: char) -> String {
    let mut out = String::with_capacity(t.len() + 2);
    for c in t.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out
}

/// `` `name` ``.
pub fn ident(name: &str) -> String {
    format!("`{}`", escaped(name, '`'))
}

/// `` `project`.`dataset`.`table` ``.
pub fn path(names: &[&str]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

/// `'text'`.
pub fn text_literal(t: &str) -> Result<String, String> {
    Ok(format!("'{}'", escaped(t, '\'')))
}

fn literal(v: &Literal) -> Result<String, String> {
    Ok(match v {
        Literal::Logical(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Literal::Int(n) => n.to_string(),
        Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) | Literal::Fraction { .. } => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
        Literal::Text(t) => text_literal(t)?,
        Literal::Date { year, month, day } => {
            if !(1..=9999).contains(year) {
                return Err(format!("the year {year} is outside BigQuery's dates (1–9999)"));
            }
            format!("DATE '{year:04}-{month:02}-{day:02}'")
        }
    })
}

/// The dialect of [`sql_text`]. BigQuery sorts `NaN` before every number (its documentation, "Data
/// types", *Ordering floating point values*), where M puts it after them.
#[derive(Default)]
struct GoogleSql {
    /// The columns in scope that may hold `NaN` (`FLOAT64`).
    may_be_nan: Vec<String>,
}

impl Dialect for GoogleSql {
    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        literal(v)
    }

    fn scope(&mut self, columns: &[RemoteColumn]) {
        let may = |c: &&RemoteColumn| c.ty == RemoteType::Double;
        self.may_be_nan = columns.iter().filter(may).map(|c| c.name.clone()).collect();
    }

    fn sort_key(&self, column: &str, _descending: bool, word: &str) -> String {
        let c = ident(column);
        if self.may_be_nan.iter().any(|x| x == column) {
            format!("IS_NAN({c}) {word}, {c} {word}")
        } else {
            format!("{c} {word}")
        }
    }
}

/// `SELECT … FROM table [LEFT JOIN …] [WHERE …] [ORDER BY …] [LIMIT n]` over `table` (a quoted
/// path) whose columns are `columns`; `joined` holds each joined table's quoted path and
/// columns, in the order of [`RemoteQuery::joins`].
pub fn select(
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
) -> Result<String, String> {
    sql_text::select_limit(
        &mut GoogleSql::default(),
        q,
        table,
        columns,
        joined,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |d, g, from, all| grouped(d, q, g, from, all),
    )
}

/// `SELECT keys, aggregates FROM table [WHERE …] GROUP BY keys`; without keys, `HAVING COUNT(*)
/// > 0` (no row for no rows, as M). A row expression with a double among its parts casts every
/// column to `FLOAT64`; otherwise its whole numbers are `INT64` and its decimals stay `NUMERIC`
/// (a Currency rounding's too, by `NUMERIC '0.0001'`).
fn grouped(
    d: &mut GoogleSql,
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
                if q.wide_sums && c.ty == RemoteType::Int64 {
                    // a sum of `INT64` past one is an error
                    format!("SUM(CAST({} AS NUMERIC))", ident(&c.name))
                } else {
                    format!("SUM({})", ident(&c.name))
                }
            }
            AggFn::Min(c) => {
                let of = find_column(columns, c)?;
                let c = ident(&of.name);
                match of.ty {
                    // (its `MIN` is `NaN` where one is; M's only where all are)
                    RemoteType::Double => {
                        format!("IF(COUNTIF(NOT IS_NAN({c})) = 0, MIN({c}), MIN(IF(IS_NAN({c}), NULL, {c})))")
                    }
                    _ => format!("MIN({c})"),
                }
            }
            AggFn::Max(c) => format!("MAX({})", ident(&find_column(columns, c)?.name)),
            AggFn::Count(c) => format!("COUNT({})", ident(&find_column(columns, c)?.name)),
            AggFn::Rows => "COUNT(*)".to_string(),
            AggFn::Row(f, e) => {
                let kind = e
                    .kind(&|c| columns.iter().find(|x| x.name == c).map(|x| x.ty))
                    .ok_or("a row expression the source would not compute as the model does")?;
                // M computes whole numbers as doubles, which overflow nothing
                let kind = if q.wide_sums && kind == RowKind::Whole {
                    RowKind::Double
                } else {
                    kind
                };
                let value = |c: &str, ty: RemoteType, kind: RowKind| match (kind, ty) {
                    (RowKind::Double, _) => format!("CAST({} AS FLOAT64)", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS INT64)", ident(c)),
                };
                let real = |x: f64| format!("CAST({x:e} AS FLOAT64)");
                let units = |e: &str| format!("CAST(CAST(({e}) * 10000 AS INT64) AS FLOAT64)");
                let whole = |e: &str| format!("CAST({e} AS INT64)");
                let same = |n: &'static str| n;
                let w = RowSql {
                    ident: &ident,
                    value: &value,
                    real: &real,
                    double_product: "",
                    units: &units,
                    whole: &whole,
                    ten_thousandth: "NUMERIC '0.0001'",
                    function: &same,
                    text: &text_literal,
                    text_column: &|c: &RemoteColumn| ident(&c.name),
                    date: &literal,
                    date_column: &|c: &RemoteColumn| ident(&c.name),
                    nan: "",
                    wide_int: "",
                    wide_decimal: "",
                };
                format!("{}({})", f.sql(), e.sql(kind, columns, &w)?)
            }
        };
        items.push(format!("{e} AS {}", ident(&a.name)));
    }
    sql_text::grouped(d, q, &g.keys, columns, table, items, "COUNT(*)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_data::connect::{Aggregate, CmpOp, Join, JoinKey, ListFn, Pred, RowExpr, SortKey};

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
            col("ID", RemoteType::Int64),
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
                    values: vec![Literal::Text("O'B\\\u{1}".into())],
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
        let table = path(&["my-project", "shop", "t"]);
        assert_eq!(table, "`my-project`.`shop`.`t`");
        assert_eq!(
            select(&q, &table, &cols(), &[]).unwrap(),
            "SELECT `DAY`, `ID` FROM `my-project`.`shop`.`t` WHERE (`ID` <> -3 OR `ID` IS NULL) \
             AND `DAY` >= DATE '2026-01-02' AND `na\\`me` IN ('O\\'B\\\\\\u0001') AND FALSE \
             ORDER BY `DAY` DESC NULLS LAST, `ID` ASC NULLS FIRST LIMIT 10"
        );
        let ancient = RemoteQuery {
            filter: vec![Pred::Compare {
                column: "DAY".into(),
                op: CmpOp::Eq,
                value: Literal::Date {
                    year: 0,
                    month: 12,
                    day: 31,
                },
            }],
            ..Default::default()
        };
        assert!(select(&ancient, "t", &cols(), &[]).is_err());
    }

    /// BigQuery puts `NaN` before the numbers, M after them: the first rows are not the same.
    #[test]
    fn doubles_are_sorted_as_m_sorts_them_and_groups_are_filtered_and_cut() {
        let columns = [col("ID", RemoteType::Int64), col("X", RemoteType::Double)];
        let by = |column: &str| {
            vec![SortKey {
                column: column.into(),
                descending: true,
            }]
        };
        let q = RemoteQuery {
            columns: Some(vec!["ID".into()]),
            sort: by("X"),
            limit: Some(3),
            ..Default::default()
        };
        assert_eq!(
            select(&q, "t", &columns, &[]).unwrap(),
            "SELECT `ID` FROM t ORDER BY IS_NAN(`X`) DESC NULLS LAST, `X` DESC NULLS LAST LIMIT 3"
        );
        let q = RemoteQuery {
            group: Some(Grouping {
                keys: vec!["ID".into()],
                aggregates: vec![Aggregate {
                    name: "n".into(),
                    function: AggFn::Rows,
                }],
            }),
            having: vec![Pred::NotNull("n".into())],
            sort: by("n"),
            limit: Some(3),
            ..Default::default()
        };
        assert_eq!(
            select(&q, "t", &columns, &[]).unwrap(),
            "SELECT `ID`, `n` FROM (SELECT `ID`, COUNT(*) AS `n` FROM t GROUP BY `ID`) AS `bicraft_groups` \
             WHERE `n` IS NOT NULL ORDER BY `n` DESC NULLS LAST LIMIT 3"
        );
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
                table: vec!["p".into(), "s".into(), "c".into()],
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
        let c = vec![col("CID", RemoteType::Int64), col("NAME", RemoteType::Text)];
        assert_eq!(
            select(&q, "`p`.`s`.`t`", &cols(), &[("`p`.`s`.`c`".into(), c)]).unwrap(),
            "SELECT `CNAME`, SUM(`ID`) AS `s`, SUM(`AMOUNT`) AS `a`, COUNT(`ID`) AS `n`, \
             COUNT(*) AS `r` FROM `p`.`s`.`t` LEFT JOIN (SELECT `CID` AS `bicraft_join0_key0`, `NAME` AS \
             `CNAME` FROM `p`.`s`.`c` WHERE `CID` IS NOT NULL) AS `bicraft_join0` ON `ID` = \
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
        // DAX's Currency rounding: the rounded double's whole number of ten-thousandths, an
        // `INT64`, by the exact `NUMERIC '0.0001'`, never by the `FLOAT64` literal `0.0001`
        let sql = select(&round, "t", &cols(), &[]).unwrap();
        let units = "CAST(CAST((`AMOUNT`) * 10000 AS INT64) AS FLOAT64)";
        let tail = " AS INT64) * NUMERIC '0.0001')";
        assert!(sql.contains(&format!("FLOOR(ABS({units}))")), "{sql}");
        assert!(sql.contains(tail), "{sql}");
        assert!(!sql.contains("* 0.0001"), "{sql}");
        assert!(sql.ends_with(" HAVING COUNT(*) > 0"), "{sql}");
    }

    /// BigQuery's least of numbers among which one is none is none; M's is the least of the others.
    #[test]
    fn the_least_of_doubles_leaves_out_those_that_are_no_number() {
        let least = |ty| {
            let q = RemoteQuery {
                group: Some(Grouping {
                    keys: Vec::new(),
                    aggregates: vec![Aggregate {
                        name: "m".into(),
                        function: AggFn::Min("x".into()),
                    }],
                }),
                ..RemoteQuery::default()
            };
            select(&q, "t", &[col("x", ty)], &[]).unwrap()
        };
        let sql = least(RemoteType::Double);
        assert!(
            sql.contains("IF(COUNTIF(NOT IS_NAN(`x`)) = 0, MIN(`x`), MIN(IF(IS_NAN(`x`), NULL, `x`)))"),
            "{sql}"
        );
        assert!(least(RemoteType::Int64).contains("SELECT MIN(`x`)"));
    }

    /// M adds doubles up: a sum of whole numbers past 64 bits is a number, here and in a product.
    #[test]
    fn sums_past_64_bits_are_numbers() {
        use bicraft_data::connect::{ListFn, RowExpr};
        let id = || Box::new(RowExpr::Column("ID".into()));
        let agg = |name: &str, function| Aggregate {
            name: name.into(),
            function,
        };
        let mut q = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: vec![
                    agg("s", AggFn::Sum("ID".into())),
                    agg("p", AggFn::Row(ListFn::Sum, RowExpr::Mul(id(), id()))),
                ],
            }),
            wide_sums: true,
            ..Default::default()
        };
        let whole = [RemoteColumn {
            ty: RemoteType::Int64,
            ..cols()[0].clone()
        }];
        let sql = |q: &RemoteQuery| select(q, "T", &whole, &[]).unwrap();
        let wide = sql(&q);
        assert!(
            wide.contains("AS NUMERIC") && wide.contains("AS FLOAT64"),
            "{wide}"
        );
        // the model's own sums are 64-bit ones
        q.wide_sums = false;
        let narrow = sql(&q);
        assert!(
            !narrow.contains("AS NUMERIC") && !narrow.contains("AS FLOAT64"),
            "{narrow}"
        );
    }
}
