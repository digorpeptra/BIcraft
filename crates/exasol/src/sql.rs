//! Exasol SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation (Exasol's
//! SQL reference: `SELECT` with `LIMIT`, `ORDER BY … NULLS FIRST | LAST`, date literals
//! `DATE'yyyy-mm-dd'`; the system views `SYS.EXA_ALL_TABLES` and `SYS.EXA_ALL_VIEWS`).
//!
//! Identifiers are double-quoted (`"` doubled inside), so they keep their case. A folded filter
//! compares with numbers, `TRUE`/`FALSE` and dates written from typed values; a text literal is
//! `'…'` with `'` doubled, and the empty text is refused: Exasol reads `''` as NULL, so no
//! comparison with it keeps the rows M keeps. A row limit is `LIMIT n`. Sorts write `NULLS FIRST`
//! ascending and `NULLS LAST` descending, M's order (Exasol's own default puts NULLs last both
//! ways).
//!
//! Exasol's integers are `DECIMAL(p, 0)`: `BIGINT` is `DECIMAL(36, 0)`, and a `SUM` of a
//! `DECIMAL(p, s)` column is a `DECIMAL(36, s)`, so sums need no widening cast as SAP HANA's
//! do; row expressions are still cast as the shared writer asks ([`RowSql`]), to `BIGINT` and
//! `DOUBLE PRECISION`.
//!
//! Role: write sql

use bicraft_data::connect::{
    AggFn, Grouping, ListFn, Literal, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};
use bicraft_data::sql_text::{self, Dialect, find_column};

/// `"name"`.
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `"a"."b"`.
pub fn path(names: &[&str]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

/// `'text'`.
pub fn text_literal(t: &str) -> Result<String, String> {
    if t.contains('\0') {
        return Err("an Exasol text constant cannot hold a NUL character".into());
    }
    if t.is_empty() {
        return Err("Exasol reads the empty text as NULL".into());
    }
    Ok(format!("'{}'", t.replace('\'', "''")))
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
                return Err(format!("the year {year} is outside Exasol's dates"));
            }
            format!("DATE'{year:04}-{month:02}-{day:02}'")
        }
    })
}

/// The dialect of [`sql_text`].
struct Exasol;

impl Dialect for Exasol {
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
/// columns, in the order of [`RemoteQuery::joins`]. A limit of no rows reads none (an outer
/// `WHERE 1 = 0`, so the columns stay).
pub fn select(
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
) -> Result<String, String> {
    let mut unlimited = q.clone();
    unlimited.limit = None;
    let sql = sql_text::select_limit(
        &mut Exasol,
        &unlimited,
        table,
        columns,
        joined,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |_, g, from, all| grouped(q, g, from, all),
    )?;
    Ok(match q.limit {
        Some(0) if q.group.is_none() => format!("SELECT * FROM ({sql}) AS \"bicraft_none\" WHERE 1 = 0"),
        Some(n) if q.group.is_none() => format!("{sql} LIMIT {n}"),
        _ => sql,
    })
}

/// `SELECT keys, aggregates FROM table [WHERE …] GROUP BY keys`; without keys, a `HAVING` on
/// `COUNT(*)` (no row for no rows, as M). A row expression never computes in a narrow type: whole
/// columns and constants are cast to `BIGINT`, or every column to `DOUBLE PRECISION` when a
/// double is among its parts; decimals stay exact.
fn grouped(q: &RemoteQuery, g: &Grouping, table: &str, columns: &[RemoteColumn]) -> Result<String, String> {
    let mut items: Vec<String> = Vec::new();
    for k in &g.keys {
        items.push(ident(&find_column(columns, k)?.name));
    }
    for a in &g.aggregates {
        let e = match &a.function {
            AggFn::Sum(c) => format!("SUM({})", ident(&find_column(columns, c)?.name)),
            AggFn::Min(c) => format!("MIN({})", ident(&find_column(columns, c)?.name)),
            AggFn::Max(c) => format!("MAX({})", ident(&find_column(columns, c)?.name)),
            AggFn::Count(c) => format!("COUNT({})", ident(&find_column(columns, c)?.name)),
            AggFn::Rows => "COUNT(*)".to_string(),
            AggFn::Row(f, e) => {
                let kind = e
                    .kind(&|c| columns.iter().find(|x| x.name == c).map(|x| x.ty))
                    .ok_or("a row expression the source would not compute as the model does")?;
                let value = |c: &str, ty: RemoteType, kind: RowKind| match (kind, ty) {
                    (RowKind::Double, _) => format!("CAST({} AS DOUBLE PRECISION)", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS BIGINT)", ident(c)),
                };
                let real = |x: f64| format!("CAST({x:e} AS DOUBLE PRECISION)");
                let int = |n: i64| format!("CAST({n} AS BIGINT)");
                let units = |e: &str| {
                    format!("CAST(CAST(CAST(({e}) AS DECIMAL(31, 4)) * 10000 AS BIGINT) AS DOUBLE PRECISION)")
                };
                let whole = |e: &str| format!("CAST({e} AS BIGINT)");
                let w = RowSql {
                    ident: &ident,
                    value: &value,
                    real: &real,
                    double_product: "",
                    units: &units,
                    whole: &whole,
                    ten_thousandth: "0.0001",
                    function: &|f| f,
                    text: &text_literal,
                    text_column: &|c: &RemoteColumn| ident(&c.name),
                    date: &literal,
                    date_column: &|c: &RemoteColumn| ident(&c.name),
                    nan: "",
                    wide_int: "",
                    wide_decimal: "",
                };
                let e = format!("{}({})", f.sql(), e.sql_typed(kind, columns, &w, &int)?);
                if kind == RowKind::Whole && *f == ListFn::Sum {
                    format!("CAST({e} AS BIGINT)")
                } else {
                    e
                }
            }
        };
        items.push(format!("{e} AS {}", ident(&a.name)));
    }
    sql_text::grouped(&mut Exasol, q, &g.keys, columns, table, items, "COUNT(*)")
}

/// The statement whose answer gives a table's columns, without rows.
pub fn columns(table: &str) -> String {
    format!("SELECT * FROM {table} WHERE 1 = 0")
}

/// The tables and views the user may read (Exasol's `EXA_ALL_TABLES` and `EXA_ALL_VIEWS`):
/// schema, name and `TABLE` or `VIEW`.
pub const OBJECTS: &str = "SELECT TABLE_SCHEMA, TABLE_NAME, 'TABLE' FROM SYS.EXA_ALL_TABLES \
     UNION ALL SELECT VIEW_SCHEMA, VIEW_NAME, 'VIEW' FROM SYS.EXA_ALL_VIEWS ORDER BY 1, 2";

/// Whether a listed object's kind is a view.
pub fn is_view(kind: &str) -> bool {
    kind.trim() == "VIEW"
}

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_data::connect::{Aggregate, CmpOp, Join, JoinKey, Pred, SortKey};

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
            col("na\"me", RemoteType::Text),
            col("DAY", RemoteType::Date),
            col("AMT", RemoteType::Decimal),
        ]
    }

    #[test]
    fn selects_fold_filters_sorts_and_limits() {
        let q = RemoteQuery {
            table: vec!["S".into(), "T".into()],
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
                    column: "na\"me".into(),
                    values: vec![Literal::Text("O'B".into())],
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
            select(&q, "\"S\".\"T\"", &cols(), &[]).unwrap(),
            "SELECT \"DAY\", \"ID\" FROM \"S\".\"T\" WHERE (\"ID\" <> -3 OR \"ID\" IS NULL) \
             AND \"DAY\" >= DATE'2026-01-02' AND \"na\"\"me\" IN ('O''B') \
             ORDER BY \"DAY\" DESC NULLS LAST, \"ID\" ASC NULLS FIRST LIMIT 10"
        );
        let none = RemoteQuery {
            limit: Some(0),
            ..Default::default()
        };
        assert_eq!(
            select(&none, "T", &cols(), &[]).unwrap(),
            "SELECT * FROM (SELECT \"ID\", \"na\"\"me\", \"DAY\", \"AMT\" FROM T) AS \"bicraft_none\" WHERE 1 = 0"
        );
        // the empty text is NULL to Exasol: such a filter does not fold
        let empty = RemoteQuery {
            filter: vec![Pred::In {
                column: "na\"me".into(),
                values: vec![Literal::Text(String::new())],
            }],
            ..Default::default()
        };
        assert!(select(&empty, "T", &cols(), &[]).is_err());
        assert_eq!(path(&["a\"", "b"]), "\"a\"\"\".\"b\"");
        assert!(OBJECTS.contains("EXA_ALL_VIEWS") && is_view("VIEW") && !is_view("TABLE"));
        assert_eq!(columns("\"S\".\"T\""), "SELECT * FROM \"S\".\"T\" WHERE 1 = 0");
    }

    #[test]
    fn groups_and_joins() {
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        let q = RemoteQuery {
            group: Some(Grouping {
                keys: vec!["CNAME".into()],
                aggregates: vec![
                    agg("s", AggFn::Sum("ID".into())),
                    agg("a", AggFn::Sum("AMT".into())),
                    agg("lo", AggFn::Min("DAY".into())),
                    agg("r", AggFn::Rows),
                ],
            }),
            joins: vec![Join {
                table: vec!["S".into(), "C".into()],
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
            select(&q, "\"S\".\"T\"", &cols(), &[("\"S\".\"C\"".into(), c)]).unwrap(),
            "SELECT \"CNAME\", SUM(\"ID\") AS \"s\", SUM(\"AMT\") AS \"a\", MIN(\"DAY\") AS \"lo\", \
             COUNT(*) AS \"r\" FROM \"S\".\"T\" LEFT JOIN (SELECT \"CID\" AS \"bicraft_join0_key0\", \
             \"NAME\" AS \"CNAME\" FROM \"S\".\"C\" WHERE \"CID\" IS NOT NULL) AS \"bicraft_join0\" \
             ON \"ID\" = \"bicraft_join0_key0\" GROUP BY \"CNAME\""
        );
    }
}
