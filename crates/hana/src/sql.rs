//! SAP HANA SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation (SAP
//! HANA SQL Reference: identifiers, literals, `LIMIT`, `ORDER BY … NULLS FIRST`, the catalog views
//! `SYS.TABLES` and `SYS.VIEWS`).
//!
//! Identifiers are double-quoted (`"` doubled inside), so they keep their case. A folded filter
//! compares with numbers, `TRUE`/`FALSE` and dates (`DATE'yyyy-mm-dd'`) written from typed
//! values; a text literal is `'…'` with `'` doubled (text columns never fold a comparison: BIcraft
//! does not know how a column's collation compares). A row limit is `LIMIT n`. Sorts write
//! `NULLS FIRST` ascending and `NULLS LAST` descending, M's order.
//!
//! Role: write sql

use bicraft_data::connect::{
    AggFn, Grouping, ListFn, Literal, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};
#[cfg(test)]
use bicraft_data::connect::{CmpOp, Pred};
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
        return Err("an SAP HANA text constant cannot hold a NUL character".into());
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
                return Err(format!("the year {year} is outside SAP HANA's dates"));
            }
            format!("DATE'{year:04}-{month:02}-{day:02}'")
        }
    })
}

/// The dialect of [`sql_text`].
struct Hana;

impl Dialect for Hana {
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

/// `SELECT … FROM table [LEFT JOIN …] [WHERE …] [ORDER BY …] [LIMIT n]` over
/// `table` (a quoted name) whose columns are `columns`; `joined` holds each joined table's
/// quoted name and columns, in the order of [`RemoteQuery::joins`]. A limit of no rows reads
/// none (an outer `WHERE 1 = 0`, so the columns stay).
pub fn select(
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
) -> Result<String, String> {
    let mut unlimited = q.clone();
    unlimited.limit = None;
    let sql = sql_text::select_limit(
        &mut Hana,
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

/// `SELECT keys, aggregates FROM table [WHERE …] GROUP BY keys`: sums of `SMALLINT` and `INTEGER`
/// columns are taken as `BIGINT` (SAP HANA may sum them in their own type, which overflows; M does
/// not); without keys, `HAVING COUNT(*) > 0` (no row for no rows, as M). A row expression never
/// computes in `INTEGER`: whole columns and constants are cast to `BIGINT`, or every column to
/// `DOUBLE` when a double is among its parts; decimals stay exact.
fn grouped(q: &RemoteQuery, g: &Grouping, table: &str, columns: &[RemoteColumn]) -> Result<String, String> {
    let mut items: Vec<String> = Vec::new();
    for k in &g.keys {
        items.push(ident(&find_column(columns, k)?.name));
    }
    for a in &g.aggregates {
        let e = match &a.function {
            AggFn::Sum(c) => {
                let c = find_column(columns, c)?;
                if matches!(c.ty, RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32) {
                    format!("SUM(CAST({} AS BIGINT))", ident(&c.name))
                } else if q.wide_sums && c.ty == RemoteType::Int64 {
                    // a sum of `BIGINT` past one is an error
                    format!("SUM(CAST({} AS DECIMAL(38, 0)))", ident(&c.name))
                } else {
                    format!("SUM({})", ident(&c.name))
                }
            }
            AggFn::Min(c) => format!("MIN({})", ident(&find_column(columns, c)?.name)),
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
                    (RowKind::Double, _) => format!("CAST({} AS DOUBLE)", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS BIGINT)", ident(c)),
                };
                let real = |x: f64| format!("CAST({x:e} AS DOUBLE)");
                let int = |n: i64| format!("CAST({n} AS BIGINT)");
                let units = |e: &str| {
                    format!("CAST(CAST(CAST(({e}) AS DECIMAL(31, 4)) * 10000 AS BIGINT) AS DOUBLE)")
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
    sql_text::grouped(&mut Hana, q, &g.keys, columns, table, items, "COUNT(*)")
}

/// The statement whose answer gives a table's columns, without rows.
pub fn columns(table: &str) -> String {
    format!("SELECT * FROM {table} LIMIT 0")
}

/// The tables (not SAP HANA's own) and views the user may read, outside SAP HANA's schemas
/// (`SYS`, `_SYS_*`, `SAP_*`, `UIS`, `HANA_XS_BASE`, `XSSQLCC_*`): schema, name and `TABLE` or
/// `VIEW`.
pub const OBJECTS: &str = "SELECT SCHEMA_NAME, TABLE_NAME, 'TABLE' FROM SYS.TABLES WHERE IS_SYSTEM_TABLE = 'FALSE' \
     AND SCHEMA_NAME NOT IN ('SYS', 'UIS', 'HANA_XS_BASE') AND SCHEMA_NAME NOT LIKE '\\_SYS%' ESCAPE '\\' \
     AND SCHEMA_NAME NOT LIKE 'SAP\\_%' ESCAPE '\\' AND SCHEMA_NAME NOT LIKE 'XSSQLCC\\_%' ESCAPE '\\' \
     UNION ALL SELECT SCHEMA_NAME, VIEW_NAME, 'VIEW' FROM SYS.VIEWS \
     WHERE SCHEMA_NAME NOT IN ('SYS', 'UIS', 'HANA_XS_BASE') AND SCHEMA_NAME NOT LIKE '\\_SYS%' ESCAPE '\\' \
     AND SCHEMA_NAME NOT LIKE 'SAP\\_%' ESCAPE '\\' AND SCHEMA_NAME NOT LIKE 'XSSQLCC\\_%' ESCAPE '\\' \
     ORDER BY 1, 2";

/// Whether a listed object's kind is a view.
pub fn is_view(kind: &str) -> bool {
    kind.trim() == "VIEW"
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
            col("na\"me", RemoteType::Text),
            col("DAY", RemoteType::Date),
            col("BIG", RemoteType::Int64),
        ]
    }

    #[test]
    fn selects_fold_filters_sorts_and_limits() {
        let q = RemoteQuery {
            table: vec!["S.T".into()],
            columns: Some(vec!["DAY".into(), "ID".into()]),
            filter: vec![
                Pred::Compare {
                    column: "ID".into(),
                    op: CmpOp::Ne,
                    value: Literal::Int(-3),
                },
                Pred::And(vec![
                    Pred::NotNull("DAY".into()),
                    Pred::Compare {
                        column: "DAY".into(),
                        op: CmpOp::Ge,
                        value: Literal::Date {
                            year: 2026,
                            month: 1,
                            day: 2,
                        },
                    },
                ]),
                Pred::In {
                    column: "na\"me".into(),
                    values: vec![Literal::Text("O'B".into())],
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
            select(&q, "\"S\".\"T\"", &cols(), &[]).unwrap(),
            "SELECT \"DAY\", \"ID\" FROM \"S\".\"T\" WHERE (\"ID\" <> -3 OR \"ID\" IS NULL) AND \"DAY\" IS NOT NULL \
             AND \"DAY\" >= DATE'2026-01-02' AND \"na\"\"me\" IN ('O''B') AND 1 = 0 \
             ORDER BY \"DAY\" DESC NULLS LAST, \"ID\" ASC NULLS FIRST LIMIT 10"
        );
        let none = RemoteQuery {
            limit: Some(0),
            ..Default::default()
        };
        assert_eq!(
            select(&none, "T", &cols(), &[]).unwrap(),
            "SELECT * FROM (SELECT \"ID\", \"na\"\"me\", \"DAY\", \"BIG\" FROM T) AS \"bicraft_none\" WHERE 1 = 0"
        );
        let ancient = RemoteQuery {
            filter: vec![Pred::Compare {
                column: "DAY".into(),
                op: CmpOp::Eq,
                value: Literal::Date {
                    year: 0,
                    month: 1,
                    day: 1,
                },
            }],
            ..Default::default()
        };
        assert!(select(&ancient, "T", &cols(), &[]).is_err());
        assert_eq!(path(&["a\"", "b"]), "\"a\"\"\".\"b\"");
        assert!(OBJECTS.contains("SYS.VIEWS"));
        assert!(is_view("VIEW") && !is_view("TABLE"));
    }

    #[test]
    fn groups_and_joins() {
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        let q = RemoteQuery {
            filter: vec![Pred::NotNull("ID".into())],
            group: Some(Grouping {
                keys: vec!["CNAME".into()],
                aggregates: vec![
                    agg("s", AggFn::Sum("ID".into())),
                    agg("b", AggFn::Sum("BIG".into())),
                    agg("lo", AggFn::Min("DAY".into())),
                    agg("n", AggFn::Count("ID".into())),
                    agg("r", AggFn::Rows),
                ],
            }),
            joins: vec![Join {
                table: vec!["S.C".into()],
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
            select(&q, "\"S\".\"T\"", &cols(), &[("\"S\".\"C\"".into(), c)]).unwrap(),
            "SELECT \"CNAME\", SUM(CAST(\"ID\" AS BIGINT)) AS \"s\", SUM(\"BIG\") AS \"b\", MIN(\"DAY\") AS \"lo\", \
             COUNT(\"ID\") AS \"n\", COUNT(*) AS \"r\" FROM \"S\".\"T\" LEFT JOIN (SELECT \"CID\" AS \
             \"bicraft_join0_key0\", \"NAME\" AS \"CNAME\" FROM \"S\".\"C\" WHERE \"CID\" IS NOT NULL) AS \
             \"bicraft_join0\" ON \"ID\" = \"bicraft_join0_key0\" WHERE \"ID\" IS NOT NULL GROUP BY \"CNAME\""
        );
        let all = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: vec![agg("s", AggFn::Sum("ID".into()))],
            }),
            ..Default::default()
        };
        assert_eq!(
            select(&all, "T", &cols(), &[]).unwrap(),
            "SELECT SUM(CAST(\"ID\" AS BIGINT)) AS \"s\" FROM T HAVING COUNT(*) > 0"
        );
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
            wide.contains("AS DECIMAL(38, 0)") && wide.contains("AS DOUBLE"),
            "{wide}"
        );
        // the model's own sums are 64-bit ones
        q.wide_sums = false;
        let narrow = sql(&q);
        assert!(
            !narrow.contains("AS DECIMAL(38, 0)") && !narrow.contains("AS DOUBLE"),
            "{narrow}"
        );
    }
}
