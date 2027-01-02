//! Db2 SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation (IBM Db2 SQL
//! Reference: identifiers, constants, the fetch-first clause, the catalog views).
//!
//! Identifiers are double-quoted (`"` doubled inside), so they keep their case. A folded filter
//! compares with numbers, `TRUE`/`FALSE` and dates (`DATE('yyyy-mm-dd')`) written from typed
//! values; a text literal is `'…'` with `'` doubled (text columns never fold a comparison: a
//! database's collation may ignore case, and Db2 pads comparisons with blanks). A row limit is
//! `FETCH FIRST n ROWS ONLY`, which every Db2 platform reads. Db2 sorts nulls last ascending:
//! sorts write `NULLS FIRST` ascending and `NULLS LAST` descending, M's order.
//!
//! IBM Informix ([`Flavor::Informix`], reached over the same DRDA client) gets its own dialect,
//! limited to what IBM's Informix SQL documentation describes: identifiers that are regular
//! lower-case names stay unquoted (Informix reads double quotes as identifiers only while
//! `DELIMIDENT` is set; other names are double-quoted and need it), a row limit is `SELECT FIRST
//! n`, sorts are plain `ASC`/`DESC` (Informix sorts nulls first ascending and last descending, M's
//! order), dates are `MDY(month, day, year)` (independent of `DBDATE`), logical constants `'t'` and
//! `'f'`, doubles `FLOAT`, and the listing reads `systables` (user objects from `tabid` 100).
//!
//! Role: write sql

use bicraft_data::connect::{
    AggFn, Grouping, ListFn, Literal, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};
#[cfg(test)]
use bicraft_data::connect::{CmpOp, Pred};
use bicraft_data::sql_text::{self, Dialect, find_column};

/// The server family a statement is written for: both speak DRDA, with different SQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Db2,
    Informix,
}

/// `"name"`.
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Whether Informix reads `name` unquoted as itself: a lower-case letter or `_`, then lower-case
/// letters, digits, `_` or `$`, at most 128 bytes (Informix folds undelimited names to lower
/// case, so only lower-case names keep their spelling).
fn informix_plain(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 128
        && chars.next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '$'))
}

/// An identifier as `flavor` reads it: Db2's always quoted, Informix's unquoted when it can be.
pub fn ident_for(flavor: Flavor, name: &str) -> String {
    match flavor {
        Flavor::Informix if informix_plain(name) => name.to_string(),
        _ => ident(name),
    }
}

/// `"a"."b"`.
pub fn path(names: &[&str]) -> String {
    path_for(Flavor::Db2, names)
}

/// A table's path as `flavor` reads it.
pub fn path_for(flavor: Flavor, names: &[&str]) -> String {
    names
        .iter()
        .map(|n| ident_for(flavor, n))
        .collect::<Vec<_>>()
        .join(".")
}

/// `'text'`.
pub fn text_literal(t: &str) -> Result<String, String> {
    if t.contains('\0') {
        return Err("a Db2 text constant cannot hold a NUL character".into());
    }
    Ok(format!("'{}'", t.replace('\'', "''")))
}

fn literal(flavor: Flavor, v: &Literal) -> Result<String, String> {
    Ok(match (flavor, v) {
        (Flavor::Db2, Literal::Logical(b)) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        (Flavor::Informix, Literal::Logical(b)) => if *b { "'t'" } else { "'f'" }.to_string(),
        (_, Literal::Int(n)) => n.to_string(),
        (
            _,
            Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) | Literal::Fraction { .. },
        ) => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
        (_, Literal::Text(t)) => text_literal(t)?,
        (_, Literal::Date { year, month, day }) => {
            if !(1..=9999).contains(year) {
                return Err(format!("the year {year} is outside the database's dates"));
            }
            match flavor {
                Flavor::Db2 => format!("DATE('{year:04}-{month:02}-{day:02}')"),
                Flavor::Informix => format!("MDY({month}, {day}, {year})"),
            }
        }
    })
}

/// The dialect of [`sql_text`].
struct Db2(Flavor);

impl Dialect for Db2 {
    fn ident(&self, name: &str) -> String {
        ident_for(self.0, name)
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        literal(self.0, v)
    }

    fn never(&self) -> &'static str {
        "1 = 0"
    }
}

/// `SELECT … FROM table [LEFT JOIN …] [WHERE …] [ORDER BY …] [FETCH FIRST n ROWS ONLY]` over
/// `table` (a quoted name) whose columns are `columns`; `joined` holds each joined table's
/// quoted name and columns, in the order of [`RemoteQuery::joins`]. A limit of no rows reads
/// none (`FETCH FIRST 0 ROWS` is not Db2's).
pub fn select(
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
) -> Result<String, String> {
    select_for(Flavor::Db2, q, table, columns, joined)
}

/// [`select`] in `flavor`'s SQL: Informix limits with `SELECT FIRST n …` and sorts with plain
/// `ASC`/`DESC`; a limit of no rows drops the sort inside its table expression.
pub fn select_for(
    flavor: Flavor,
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
) -> Result<String, String> {
    let mut unlimited = q.clone();
    unlimited.limit = None;
    let informix = flavor == Flavor::Informix;
    if informix && q.limit == Some(0) {
        unlimited.sort.clear();
    }
    let sql = sql_text::select_limit(
        &mut Db2(flavor),
        &unlimited,
        table,
        columns,
        joined,
        if informix {
            ("ASC", "DESC")
        } else {
            ("ASC NULLS FIRST", "DESC NULLS LAST")
        },
        |_, g, from, all| grouped(flavor, q, g, from, all),
    )?;
    let none = ident_for(flavor, "bicraft_none");
    Ok(match q.limit {
        Some(0) => format!("SELECT * FROM ({sql}) AS {none} WHERE 1 = 0"),
        Some(n) if informix => match sql.strip_prefix("SELECT ") {
            Some(rest) => format!("SELECT FIRST {n} {rest}"),
            None => return Err("a folded Informix query that does not start with SELECT".into()),
        },
        Some(n) => format!("{sql} FETCH FIRST {n} ROWS ONLY"),
        None => sql,
    })
}

/// `SELECT keys, aggregates FROM table [WHERE …] GROUP BY keys`: sums of `SMALLINT` and `INTEGER`
/// columns are taken as `BIGINT` (Db2 sums them as `INTEGER`, which overflows at 2^31; M's does
/// not); without keys, `HAVING COUNT(*) > 0` (no row for no rows, as M). A row expression never
/// computes in `INTEGER`: whole columns and constants are cast to `BIGINT`, or every column to
/// `DOUBLE` when a double is among its parts (Informix's `FLOAT`); decimals stay exact.
fn grouped(
    flavor: Flavor,
    q: &RemoteQuery,
    g: &Grouping,
    table: &str,
    columns: &[RemoteColumn],
) -> Result<String, String> {
    let ident = |n: &str| ident_for(flavor, n);
    let double = match flavor {
        Flavor::Db2 => "DOUBLE",
        Flavor::Informix => "FLOAT",
    };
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
                    format!("SUM(CAST({} AS DECIMAL(31, 0)))", ident(&c.name))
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
                    (RowKind::Double, _) => format!("CAST({} AS {double})", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS BIGINT)", ident(c)),
                };
                let real = |x: f64| format!("CAST({x:e} AS {double})");
                let int = |n: i64| format!("CAST({n} AS BIGINT)");
                let units = |e: &str| {
                    format!("CAST(CAST(CAST(({e}) AS DECIMAL(31, 4)) * 10000 AS BIGINT) AS {double})")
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
                    date: &|v: &Literal| literal(flavor, v),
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
    sql_text::grouped(&mut Db2(flavor), q, &g.keys, columns, table, items, "COUNT(*)")
}

/// The statement whose description gives a table's columns (prepared, never run).
pub fn columns(table: &str) -> String {
    format!("SELECT * FROM {table}")
}

/// The names of the `BOOLEAN` columns of the table `schema`.`item` of Db2 for Linux, UNIX and Windows.
pub fn booleans(schema: &str, item: &str) -> Result<String, String> {
    Ok(format!(
        "SELECT COLNAME FROM SYSCAT.COLUMNS WHERE TYPENAME = 'BOOLEAN' AND TABSCHEMA = {} AND TABNAME = {}",
        text_literal(schema)?,
        text_literal(item)?
    ))
}

/// Db2 for Linux, UNIX and Windows (product id `SQL…`): the tables, views and materialized
/// query tables outside the system schemas.
pub const OBJECTS_LUW: &str = "SELECT RTRIM(TABSCHEMA), TABNAME, TYPE FROM SYSCAT.TABLES \
     WHERE TYPE IN ('T', 'V', 'S') AND TABSCHEMA NOT LIKE 'SYS%' ORDER BY 1, 2";

/// Db2 for z/OS (`DSN…`).
pub const OBJECTS_ZOS: &str = "SELECT RTRIM(CREATOR), NAME, TYPE FROM SYSIBM.SYSTABLES \
     WHERE TYPE IN ('T', 'V', 'M') AND CREATOR NOT LIKE 'SYS%' ORDER BY 1, 2";

/// Db2 for i (`QSQ…`): tables, physical files, views and logical files.
pub const OBJECTS_I: &str = "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE FROM QSYS2.SYSTABLES \
     WHERE TABLE_TYPE IN ('T', 'P', 'V', 'L', 'M') AND SYSTEM_TABLE = 'N' ORDER BY 1, 2";

/// The listing of the server whose product id is `product`.
pub fn objects(product: &str) -> &'static str {
    if product.starts_with("DSN") {
        OBJECTS_ZOS
    } else if product.starts_with("QSQ") {
        OBJECTS_I
    } else {
        OBJECTS_LUW
    }
}

/// IBM Informix: the tables and views of `systables` past the system catalog (whose `tabid`s
/// stop at 99), by owner (the schema) and name.
pub const OBJECTS_INFORMIX: &str = "SELECT owner, tabname, tabtype FROM systables \
     WHERE tabid >= 100 AND tabtype IN ('T', 'V') ORDER BY 1, 2";

/// Whether a listed object's type is a view (`V`, or a logical file `L` of Db2 for i).
pub fn is_view(kind: &str) -> bool {
    matches!(kind.trim(), "V" | "L")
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
             AND \"DAY\" >= DATE('2026-01-02') AND \"na\"\"me\" IN ('O''B') AND 1 = 0 \
             ORDER BY \"DAY\" DESC NULLS LAST, \"ID\" ASC NULLS FIRST FETCH FIRST 10 ROWS ONLY"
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
        assert_eq!(objects("DSN12015"), OBJECTS_ZOS);
        assert_eq!(objects("SQL11055"), OBJECTS_LUW);
        assert!(is_view("V ") && !is_view("T"));
    }

    /// The conditions, the sort and the first rows of a grouping are those of its groups.
    #[test]
    fn groups_are_filtered_sorted_and_cut() {
        let mut q = RemoteQuery {
            group: Some(Grouping {
                keys: vec!["ID".into()],
                aggregates: vec![Aggregate {
                    name: "n".into(),
                    function: AggFn::Rows,
                }],
            }),
            having: vec![Pred::NotNull("n".into())],
            sort: vec![SortKey {
                column: "n".into(),
                descending: true,
            }],
            limit: Some(3),
            ..Default::default()
        };
        let sql = select(&q, "T", &cols(), &[]).unwrap();
        assert!(
            sql.starts_with("SELECT \"ID\", \"n\" FROM (SELECT \"ID\", "),
            "{sql}"
        );
        let end = " GROUP BY \"ID\") AS \"bicraft_groups\" WHERE \"n\" IS NOT NULL ORDER BY \"n\" DESC NULLS LAST \
                   FETCH FIRST 3 ROWS ONLY";
        assert!(sql.ends_with(end), "{sql}");
        q.limit = Some(0);
        let sql = select(&q, "T", &cols(), &[]).unwrap();
        assert!(sql.ends_with(" AS \"bicraft_none\" WHERE 1 = 0"), "{sql}");
    }

    #[test]
    fn informix_writes_its_own_sql() {
        let ifx = Flavor::Informix;
        let c = vec![
            col("id", RemoteType::Int32),
            col("Mixed", RemoteType::Text),
            col("sold", RemoteType::Date),
            col("ok", RemoteType::Logical),
            col("ratio", RemoteType::Double),
        ];
        let q = RemoteQuery {
            columns: Some(vec!["sold".into(), "id".into(), "Mixed".into()]),
            filter: vec![
                Pred::Compare {
                    column: "sold".into(),
                    op: CmpOp::Ge,
                    value: Literal::Date {
                        year: 2026,
                        month: 1,
                        day: 2,
                    },
                },
                Pred::Compare {
                    column: "ok".into(),
                    op: CmpOp::Eq,
                    value: Literal::Logical(true),
                },
            ],
            sort: vec![
                SortKey {
                    column: "sold".into(),
                    descending: true,
                },
                SortKey {
                    column: "id".into(),
                    descending: false,
                },
            ],
            limit: Some(10),
            ..Default::default()
        };
        let table = path_for(ifx, &["shop", "Orders"]);
        assert_eq!(table, "shop.\"Orders\"");
        let text = select_for(ifx, &q, &table, &c, &[]).unwrap();
        assert_eq!(
            text,
            "SELECT FIRST 10 sold, id, \"Mixed\" FROM shop.\"Orders\" WHERE sold >= MDY(1, 2, 2026) AND ok = 't' \
             ORDER BY sold DESC, id ASC"
        );
        // none of Db2's constructs Informix does not document; Db2's own text has them
        let db2 = select(&q, &path(&["shop", "Orders"]), &c, &[]).unwrap();
        for db2_only in ["FETCH FIRST", "NULLS", "DATE('", "TRUE"] {
            assert!(
                !text.contains(db2_only) && db2.contains(db2_only),
                "{db2_only}: {db2}"
            );
        }
        // no rows: the sort is dropped inside the table expression
        let none = RemoteQuery {
            limit: Some(0),
            sort: q.sort.clone(),
            ..Default::default()
        };
        assert_eq!(
            select_for(ifx, &none, "t", &c, &[]).unwrap(),
            "SELECT * FROM (SELECT id, \"Mixed\", sold, ok, ratio FROM t) AS bicraft_none WHERE 1 = 0"
        );
        let grouped = RemoteQuery {
            group: Some(Grouping {
                keys: vec!["Mixed".into()],
                aggregates: vec![
                    Aggregate {
                        name: "n".into(),
                        function: AggFn::Sum("id".into()),
                    },
                    Aggregate {
                        name: "r".into(),
                        function: AggFn::Max("ratio".into()),
                    },
                ],
            }),
            ..Default::default()
        };
        assert_eq!(
            select_for(ifx, &grouped, "t", &c, &[]).unwrap(),
            "SELECT \"Mixed\", SUM(CAST(id AS BIGINT)) AS n, MAX(ratio) AS r FROM t GROUP BY \"Mixed\""
        );
        assert!(OBJECTS_INFORMIX.contains("FROM systables WHERE tabid >= 100"));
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
            wide.contains("AS DECIMAL(31, 0)") && wide.contains("AS DOUBLE"),
            "{wide}"
        );
        // the model's own sums are 64-bit ones
        q.wide_sums = false;
        let narrow = sql(&q);
        assert!(
            !narrow.contains("AS DECIMAL(31, 0)") && !narrow.contains("AS DOUBLE"),
            "{narrow}"
        );
    }
}
