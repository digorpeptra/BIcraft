//! The SQL the Spark and Impala connectors send for the queries the evaluator folds
//! ([`RemoteQuery`]), written only with the constructs the Spark SQL, HiveQL and Impala SQL
//! references document alike: backtick identifiers (a backtick doubled), `'…'` literals with
//! backslash escapes, `DATE 'yyyy-mm-dd'`, `TRUE`/`FALSE`, `LIMIT n`, `ORDER BY … NULLS
//! FIRST`/`NULLS LAST`, left joins of subqueries and `GROUP BY` with `SUM`, `MIN`, `MAX` and
//! `COUNT`. Text columns never fold a comparison (BIcraft does not compare text as these
//! engines do in every case). See docs/formats/hiveserver2.md.
//!
//! Role: write sql

use bicraft_data::connect::{
    AggFn, Grouping, ListFn, Literal, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};
#[cfg(test)]
use bicraft_data::connect::{CmpOp, Pred};
use bicraft_data::sql_text::{self, Dialect, find_column};

/// `` `name` ``.
pub fn ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// `` `a`.`b` ``.
pub fn path(names: &[&str]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

/// `'text'`, with `\` and `'` escaped by a backslash (the three engines read backslash escapes
/// in string literals).
pub fn text_literal(t: &str) -> Result<String, String> {
    if t.contains('\0') {
        return Err("a text constant cannot hold a NUL character".into());
    }
    Ok(format!("'{}'", t.replace('\\', "\\\\").replace('\'', "\\'")))
}

fn literal(v: &Literal) -> Result<String, String> {
    Ok(match v {
        Literal::Logical(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Literal::Int(n) => n.to_string(),
        Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
        Literal::Text(t) => text_literal(t)?,
        Literal::Date { year, month, day } => {
            if !(1..=9999).contains(year) {
                return Err(format!("the year {year} is outside the dates of the source"));
            }
            format!("DATE '{year:04}-{month:02}-{day:02}'")
        }
    })
}

/// The dialect of [`sql_text`].
struct Hive;

impl Dialect for Hive {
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
        &mut Hive,
        &unlimited,
        table,
        columns,
        joined,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |_, g, from, all| grouped(q, g, from, all),
    )?;
    Ok(match q.limit {
        Some(0) if q.group.is_none() => format!("SELECT * FROM ({sql}) AS `bicraft_none` WHERE 1 = 0"),
        Some(n) if q.group.is_none() => format!("{sql} LIMIT {n}"),
        _ => sql,
    })
}

/// `SELECT keys, aggregates FROM table [WHERE …] GROUP BY keys`: sums of `TINYINT`, `SMALLINT`
/// and `INT` columns are taken as `BIGINT`; without keys, `HAVING COUNT(*) > 0` (no row for no
/// rows, as M). A row expression computes in `BIGINT`, in `DOUBLE` when a double is among its
/// parts, or in exact decimals.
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
    sql_text::grouped(&mut Hive, q, &g.keys, columns, table, items, "COUNT(*)")
}

/// The statement whose answer gives a table's columns, without rows.
pub fn columns(table: &str) -> String {
    format!("SELECT * FROM {table} LIMIT 0")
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
            col("na`me", RemoteType::Text),
            col("day", RemoteType::Date),
            col("big", RemoteType::Int64),
        ]
    }

    #[test]
    fn selects_fold_filters_sorts_and_limits() {
        let q = RemoteQuery {
            table: vec!["s.t".into()],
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
                    column: "na`me".into(),
                    values: vec![Literal::Text("O'B\\".into())],
                },
            ],
            sort: vec![SortKey {
                column: "day".into(),
                descending: true,
            }],
            limit: Some(10),
            ..Default::default()
        };
        assert_eq!(
            select(&q, "`s`.`t`", &cols(), &[]).unwrap(),
            "SELECT `day`, `id` FROM `s`.`t` WHERE (`id` <> -3 OR `id` IS NULL) AND `day` >= DATE '2026-01-02' \
             AND `na``me` IN ('O\\'B\\\\') ORDER BY `day` DESC NULLS LAST LIMIT 10"
        );
        let none = RemoteQuery {
            limit: Some(0),
            ..Default::default()
        };
        assert_eq!(
            select(&none, "t", &cols(), &[]).unwrap(),
            "SELECT * FROM (SELECT `id`, `na``me`, `day`, `big` FROM t) AS `bicraft_none` WHERE 1 = 0"
        );
        assert!(text_literal("a\0").is_err());
        assert!(
            literal(&Literal::Date {
                year: 0,
                month: 1,
                day: 1
            })
            .is_err()
        );
        assert_eq!(path(&["a", "b`"]), "`a`.`b```");
        assert_eq!(columns("`a`"), "SELECT * FROM `a` LIMIT 0");
    }

    #[test]
    fn groups_and_joins() {
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        let q = RemoteQuery {
            group: Some(Grouping {
                keys: vec!["cname".into()],
                aggregates: vec![
                    agg("s", AggFn::Sum("id".into())),
                    agg("b", AggFn::Sum("big".into())),
                    agg("r", AggFn::Rows),
                ],
            }),
            joins: vec![Join {
                table: vec!["s.c".into()],
                filter: vec![],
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
            select(&q, "`s`.`t`", &cols(), &[("`s`.`c`".into(), c)]).unwrap(),
            "SELECT `cname`, SUM(CAST(`id` AS BIGINT)) AS `s`, SUM(`big`) AS `b`, COUNT(*) AS `r` FROM `s`.`t` \
             LEFT JOIN (SELECT `cid` AS `bicraft_join0_key0`, `name` AS `cname` FROM `s`.`c`) AS `bicraft_join0` \
             ON `id` = `bicraft_join0_key0` GROUP BY `cname`"
        );
    }
}
