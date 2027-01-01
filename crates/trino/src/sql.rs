//! Trino SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation (Trino
//! documentation, *SQL statement syntax*, *Functions and operators*, `SHOW CATALOGS`,
//! `information_schema`).
//!
//! Where it differs from the other connectors' dialects (docs/formats/trino.md):
//!
//! - names are quoted with double quotes, a double quote inside doubled; Trino folds every name to
//!   lower case, quoted or not, so the names its catalogs give are lower case already;
//! - a text constant is `'…'` with `'` doubled (no backslash escapes); a text holding a NUL
//!   character is written as a Unicode literal `U&'…'` (`\0000`, a backslash doubled); texts
//!   compare by code point (no collations, no `COLLATE` clause), as M's ordinal comparison;
//! - a date is `DATE 'yyyy-mm-dd'` (years 0000–9999);
//! - Trino puts nulls last both ways by default, so sorts write `NULLS FIRST` ascending and
//!   `NULLS LAST` descending, M's order;
//! - whole numbers are cast with `CAST(… AS bigint)`, doubles `double`; a double constant is
//!   written in scientific notation (`1.5e0`: a `DOUBLE` literal), since `1.5` is a `DECIMAL`;
//! - a decimal literal such as `0.0001` is an exact `DECIMAL` in Trino, so DAX's Currency
//!   rounding multiplies its count of ten-thousandths by `0.0001` as for PostgreSQL;
//! - `CAST` of a decimal or a double to `bigint` rounds half away from zero (it does not
//!   truncate); the shared writer casts only whole values that way (the Currency's
//!   ten-thousandths, and the floor of a rounding), where truncating and rounding agree;
//! - `SUM` of a whole-number column is `bigint` already; the `CAST` the shared writer adds is
//!   kept, harmless;
//! - function names are case-insensitive; they are written in upper case as elsewhere;
//! - a `timestamp with time zone` is selected at its own offset, not under its zone's name;
//! - an empty `IN` list is not allowed: `1 = 0` stands for it.
//!
//! Role: write sql

use bicraft_data::connect::{
    AggFn, Grouping, ListFn, Literal, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};
#[cfg(test)]
use bicraft_data::connect::{CmpOp, Pred, RowExpr};
use bicraft_data::sql_text::{self, Dialect, find_column};

/// `"name"`.
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `"a"."b"."c"`.
pub fn path(names: &[&str]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

/// `'text'`, or `U&'…'` when the text holds a NUL character.
pub fn text_literal(t: &str) -> Result<String, String> {
    if !t.contains('\0') {
        return Ok(format!("'{}'", t.replace('\'', "''")));
    }
    let mut out = String::with_capacity(t.len() + 8);
    out.push_str("U&'");
    for c in t.chars() {
        match c {
            '\0' => out.push_str("\\0000"),
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("''"),
            c => out.push(c),
        }
    }
    out.push('\'');
    Ok(out)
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
            if !(0..=9999).contains(year) {
                return Err(format!("the year {year} is outside the dates written (0–9999)"));
            }
            format!("DATE '{year:04}-{month:02}-{day:02}'")
        }
    })
}

/// The dialect of [`sql_text`]. Trino sorts `NaN` first both ways and `max` passes it over (observed on
/// Trino 484 on 2026-12-23), where M puts it after every number: a sort by a column that may hold
/// it sorts first by whether it does.
#[derive(Default)]
struct Trino {
    /// The columns in scope that may hold `NaN` (`double`).
    may_be_nan: Vec<String>,
    /// The columns in scope whose values have a time zone each.
    zoned: Vec<String>,
}

impl Dialect for Trino {
    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        literal(v)
    }

    fn never(&self) -> &'static str {
        "1 = 0"
    }

    fn scope(&mut self, columns: &[RemoteColumn]) {
        let may = |c: &&RemoteColumn| c.ty == RemoteType::Double;
        self.may_be_nan = columns.iter().filter(may).map(|c| c.name.clone()).collect();
        let zoned = |c: &&RemoteColumn| c.ty == RemoteType::DateTimeZone;
        self.zoned = columns.iter().filter(zoned).map(|c| c.name.clone()).collect();
    }

    /// A moment is sent with its zone's name when it has one (`Europe/Paris`), which does not say
    /// which of the two hours of a clock turned back it is: it is asked with its offset. The offset is
    /// cut to its minutes (`+00:09:21` in Paris before 1911): the moment stays the same.
    fn selected(&self, column: &str) -> String {
        let c = ident(column);
        if self.zoned.iter().any(|x| x == column) {
            format!("at_timezone({c}, substr(format_datetime({c}, 'ZZ'), 1, 6)) AS {c}")
        } else {
            c
        }
    }

    fn sort_key(&self, column: &str, _descending: bool, word: &str) -> String {
        let c = ident(column);
        if self.may_be_nan.iter().any(|x| x == column) {
            format!("is_nan({c}) {word}, {c} {word}")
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
        &mut Trino::default(),
        q,
        table,
        columns,
        joined,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |d, g, from, all| grouped(d, q, g, from, all),
    )
}

/// `SELECT keys, aggregates FROM table [WHERE …] GROUP BY keys`; without keys, `HAVING
/// COUNT(*) > 0` (no row for no rows, as M). A row expression with a double among its parts
/// casts every column to `double`; otherwise its whole numbers are cast to `bigint` and its
/// decimals stay exact.
fn grouped(
    d: &mut Trino,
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
                    // a sum of `bigint` past one is an error
                    format!("SUM(CAST({} AS decimal(38, 0)))", ident(&c.name))
                } else {
                    format!("SUM({})", ident(&c.name))
                }
            }
            AggFn::Min(c) => format!("MIN({})", ident(&find_column(columns, c)?.name)),
            AggFn::Max(c) => {
                let c = find_column(columns, c)?;
                let x = ident(&c.name);
                if c.ty == RemoteType::Double {
                    format!("CASE WHEN bool_or(is_nan({x})) THEN nan() ELSE MAX({x}) END")
                } else {
                    format!("MAX({x})")
                }
            }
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
                    (RowKind::Double, _) => format!("CAST({} AS double)", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS bigint)", ident(c)),
                };
                let real = |x: f64| format!("CAST({x:e} AS double)");
                let int = |n: i64| format!("CAST({n} AS bigint)");
                let units = |e: &str| format!("CAST(CAST(({e}) * 10000 AS bigint) AS double)");
                let whole = |e: &str| format!("CAST({e} AS bigint)");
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
                    format!("CAST({e} AS bigint)")
                } else {
                    e
                }
            }
        };
        items.push(format!("{e} AS {}", ident(&a.name)));
    }
    sql_text::grouped(d, q, &g.keys, columns, table, items, "COUNT(*)")
}

/// The catalogs.
pub const CATALOGS: &str = "SHOW CATALOGS";

/// The schemas of `catalog`, without its `information_schema`.
pub fn schemas(catalog: &str) -> Result<String, String> {
    Ok(format!(
        "SELECT schema_name FROM {}.\"information_schema\".\"schemata\" \
         WHERE schema_name <> 'information_schema' ORDER BY schema_name",
        ident(catalog)
    ))
}

/// The tables and views of `catalog`.`schema`: name and type (`BASE TABLE`, `VIEW`).
pub fn tables(catalog: &str, schema: &str) -> Result<String, String> {
    Ok(format!(
        "SELECT table_name, table_type FROM {}.\"information_schema\".\"tables\" \
         WHERE table_schema = {} ORDER BY table_name",
        ident(catalog),
        text_literal(schema)?
    ))
}

/// The columns of `catalog`.`schema`.`table` in table order: name and type.
pub fn columns(catalog: &str, schema: &str, table: &str) -> Result<String, String> {
    Ok(format!(
        "SELECT column_name, data_type FROM {}.\"information_schema\".\"columns\" \
         WHERE table_schema = {} AND table_name = {} ORDER BY ordinal_position",
        ident(catalog),
        text_literal(schema)?,
        text_literal(table)?
    ))
}

/// Whether a `table_type` is a view's.
pub fn is_view(table_type: &str) -> bool {
    table_type.eq_ignore_ascii_case("VIEW")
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
            col("id", RemoteType::Int32),
            col("na\"me", RemoteType::Text),
            col("day", RemoteType::Date),
            col("amount", RemoteType::Decimal),
            col("price", RemoteType::Double),
        ]
    }

    /// A moment is asked with its offset; what sorts by it reads the same moment.
    #[test]
    fn a_moment_is_selected_with_its_offset() {
        let q = RemoteQuery::default();
        let columns = [col("id", RemoteType::Int32), col("at", RemoteType::DateTimeZone)];
        assert_eq!(
            select(&q, "\"t\"", &columns, &[]).unwrap(),
            "SELECT \"id\", at_timezone(\"at\", substr(format_datetime(\"at\", 'ZZ'), 1, 6)) AS \"at\" FROM \"t\""
        );
    }

    #[test]
    fn selects_fold_filters_sorts_and_limits() {
        let q = RemoteQuery {
            columns: Some(vec!["day".into(), "id".into()]),
            filter: vec![
                Pred::Compare {
                    column: "id".into(),
                    op: CmpOp::Ne,
                    value: Literal::Int(-3),
                },
                Pred::Compare {
                    column: "day".into(),
                    op: CmpOp::Ge,
                    value: Literal::Date {
                        year: 2026,
                        month: 1,
                        day: 2,
                    },
                },
                Pred::In {
                    column: "na\"me".into(),
                    values: vec![Literal::Text("O'B\\".into()), Literal::Text("a\0\\'".into())],
                },
                Pred::In {
                    column: "id".into(),
                    values: vec![],
                },
            ],
            sort: vec![
                SortKey {
                    column: "day".into(),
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
        assert_eq!(
            select(&q, "\"c\".\"s\".\"t\"", &cols(), &[]).unwrap(),
            "SELECT \"day\", \"id\" FROM \"c\".\"s\".\"t\" WHERE (\"id\" <> -3 OR \"id\" IS NULL) \
             AND \"day\" >= DATE '2026-01-02' AND \"na\"\"me\" IN ('O''B\\', U&'a\\0000\\\\''') \
             AND 1 = 0 ORDER BY \"day\" DESC NULLS LAST, \"id\" ASC NULLS FIRST LIMIT 10"
        );
        let far = RemoteQuery {
            filter: vec![Pred::Compare {
                column: "day".into(),
                op: CmpOp::Eq,
                value: Literal::Date {
                    year: 10_000,
                    month: 1,
                    day: 1,
                },
            }],
            ..Default::default()
        };
        assert!(select(&far, "t", &cols(), &[]).is_err());
        assert_eq!(path(&["a\"", "b"]), "\"a\"\"\".\"b\"");
        assert!(tables("c", "x'y").unwrap().contains("table_schema = 'x''y'"));
        assert!(is_view("VIEW") && !is_view("BASE TABLE"));
    }

    /// What a real server (484) answered otherwise than M over the same rows: `NaN` before every
    /// number in a sort and passed over by `max`, a sum of `bigint` past 64 bits an error.
    #[test]
    fn nan_and_wide_sums_are_m_s() {
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        let key = |c: &str, descending| SortKey {
            column: c.into(),
            descending,
        };
        let sorted = RemoteQuery {
            columns: Some(vec!["id".into()]),
            sort: vec![key("price", false), key("id", true)],
            ..Default::default()
        };
        assert_eq!(
            select(&sorted, "t", &cols(), &[]).unwrap(),
            "SELECT \"id\" FROM t ORDER BY is_nan(\"price\") ASC NULLS FIRST, \"price\" ASC NULLS FIRST, \
             \"id\" DESC NULLS LAST"
        );
        let columns = vec![col("n", RemoteType::Int64), col("price", RemoteType::Double)];
        let mut q = RemoteQuery {
            group: Some(Grouping {
                keys: vec!["n".into()],
                aggregates: vec![
                    agg("hi", AggFn::Max("price".into())),
                    agg("s", AggFn::Sum("n".into())),
                ],
            }),
            wide_sums: true,
            ..Default::default()
        };
        assert_eq!(
            select(&q, "t", &columns, &[]).unwrap(),
            "SELECT \"n\", CASE WHEN bool_or(is_nan(\"price\")) THEN nan() ELSE MAX(\"price\") END AS \"hi\", \
             SUM(CAST(\"n\" AS decimal(38, 0))) AS \"s\" FROM t GROUP BY \"n\""
        );
        q.wide_sums = false;
        assert_eq!(
            select(&q, "t", &columns, &[]).unwrap(),
            "SELECT \"n\", CASE WHEN bool_or(is_nan(\"price\")) THEN nan() ELSE MAX(\"price\") END AS \"hi\", \
             SUM(\"n\") AS \"s\" FROM t GROUP BY \"n\""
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
                keys: vec!["cname".into()],
                aggregates: vec![
                    agg("s", AggFn::Sum("id".into())),
                    agg("n", AggFn::Count("id".into())),
                    agg("r", AggFn::Rows),
                    agg(
                        "p",
                        AggFn::Row(
                            ListFn::Sum,
                            RowExpr::Mul(
                                Box::new(RowExpr::Column("id".into())),
                                Box::new(RowExpr::Real(1.5f64.to_bits())),
                            ),
                        ),
                    ),
                ],
            }),
            joins: vec![Join {
                table: vec!["c".into(), "s".into(), "d".into()],
                filter: vec![Pred::NotNull("cid".into())],
                keys: vec![JoinKey {
                    left: "id".into(),
                    right: "cid".into(),
                    alias: "bicraft_join0_key0".into(),
                    collation: None,
                    upper: None,
                }],
                columns: vec![("name".into(), "cname".into())],
            }],
            ..Default::default()
        };
        let c = vec![col("cid", RemoteType::Int32), col("name", RemoteType::Text)];
        assert_eq!(
            select(
                &q,
                "\"c\".\"s\".\"t\"",
                &cols(),
                &[("\"c\".\"s\".\"d\"".into(), c)]
            )
            .unwrap(),
            "SELECT \"cname\", SUM(\"id\") AS \"s\", COUNT(\"id\") AS \"n\", COUNT(*) AS \"r\", \
             SUM(CAST(\"id\" AS double) * CAST(1.5e0 AS double)) AS \"p\" FROM \"c\".\"s\".\"t\" \
             LEFT JOIN (SELECT \"cid\" AS \"bicraft_join0_key0\", \"name\" AS \"cname\" FROM \
             \"c\".\"s\".\"d\" WHERE \"cid\" IS NOT NULL) AS \"bicraft_join0\" ON \"id\" = \
             \"bicraft_join0_key0\" GROUP BY \"cname\""
        );
        let round = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: vec![agg(
                    "x",
                    AggFn::Row(
                        ListFn::Sum,
                        RowExpr::Round(Box::new(RowExpr::Units(Box::new(RowExpr::Column(
                            "amount".into(),
                        ))))),
                    ),
                )],
            }),
            ..Default::default()
        };
        // DAX's Currency rounding: the whole number of ten-thousandths by Trino's exact
        // `DECIMAL` literal 0.0001
        let sql = select(&round, "t", &cols(), &[]).unwrap();
        assert!(
            sql.contains("CAST(CAST((\"amount\") * 10000 AS bigint) AS double)"),
            "{sql}"
        );
        assert!(sql.contains(" * 0.0001"), "{sql}");
        assert!(sql.ends_with(" HAVING COUNT(*) > 0"), "{sql}");
    }
}
