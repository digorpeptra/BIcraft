//! PostgreSQL SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation.
//!
//! Identifiers are double-quoted (`"` doubled inside). A folded filter compares with numbers,
//! `TRUE`/`FALSE` and dates (`make_date(y, m, d)`) written from typed values; a text literal is
//! `'…'` with `'` doubled, or `E'…'` with `\` and `'` escaped when it holds a backslash, so it
//! reads the same whatever `standard_conforming_strings` says, and it compares under
//! `COLLATE "C"` (byte equality, as M's ordinal comparison). Sorts write `NULLS FIRST` ascending
//! and `NULLS LAST` descending, M's order (PostgreSQL's default puts nulls last ascending).

use bicraft_data::connect::{
    AggFn, Arg, Grouping, ListFn, Literal, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};
#[cfg(test)]
use bicraft_data::connect::{CmpOp, Pred};
use bicraft_data::sql_text::{self, Dialect, find_column};

use crate::proto::Param;
use crate::types::oid;

/// `"name"`.
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `"a"."b"`.
pub fn path(names: &[&str]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

/// A text literal (refused when it holds a NUL character, which PostgreSQL text cannot).
pub fn text_literal(t: &str) -> Result<String, String> {
    if t.contains('\0') {
        return Err("PostgreSQL text cannot hold a NUL character".into());
    }
    Ok(if t.contains('\\') {
        format!("E'{}'", t.replace('\\', "\\\\").replace('\'', "''"))
    } else {
        format!("'{}'", t.replace('\'', "''"))
    })
}

/// A native query's parameter as bound to its placeholder, typed as the constant it stands for
/// would be: null and text left for the server to infer from where they stand (a quoted
/// constant's `unknown`), a logical a `boolean`, a whole number up to 2^53 an `integer` or a
/// `bigint`, another finite number a `double precision`, a binary value a `bytea`. Text holding
/// a NUL character is refused (PostgreSQL text cannot hold one).
pub fn parameter(v: &Arg) -> Result<Param, String> {
    let (type_oid, value) = match v {
        Arg::Null => (0, None),
        Arg::Logical(b) => (oid::BOOL, Some(if *b { "t" } else { "f" }.to_string())),
        Arg::Number(x) if !x.is_finite() => return Err("not a finite number".into()),
        Arg::Number(x) if x.fract() == 0.0 && x.abs() <= 9_007_199_254_740_992.0 => {
            let whole = format!("{x:.0}");
            let fits = whole.parse::<i32>().is_ok();
            (if fits { oid::INT4 } else { oid::INT8 }, Some(whole))
        }
        Arg::Number(x) => (oid::FLOAT8, Some(format!("{x:e}"))),
        Arg::Text(t) if t.contains('\0') => return Err("PostgreSQL text cannot hold a NUL character".into()),
        Arg::Text(t) => (0, Some(t.clone())),
        Arg::Binary(b) => {
            let hex: String = b.iter().map(|byte| format!("{byte:02x}")).collect();
            (oid::BYTEA, Some(format!("\\x{hex}")))
        }
        _ => return Err("must be null, a logical, a number, a text or a binary value".into()),
    };
    Ok(Param {
        type_oid,
        value: value.map(String::into_bytes),
    })
}

fn literal(v: &Literal) -> Result<String, String> {
    Ok(match v {
        Literal::Logical(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Literal::Int(n) => n.to_string(),
        Literal::Text(t) => text_literal(t)?,
        Literal::Date { year, month, day } => format!("make_date({year}, {month}, {day})"),
    })
}

/// The column as a filter compares it: text under `COLLATE "C"`.
fn operand(column: &str, value: &Literal) -> String {
    match value {
        Literal::Text(_) => format!("{} COLLATE \"C\"", ident(column)),
        _ => ident(column),
    }
}

/// The dialect of [`sql_text`].
struct Pg;

impl Dialect for Pg {
    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        literal(v)
    }

    fn operand(&self, column: &str, value: &Literal) -> String {
        operand(column, value)
    }
}

/// `SELECT … FROM table [WHERE …] [ORDER BY …] [LIMIT n]` over `table` (a quoted name) whose
/// columns are `columns`; `joined` holds each joined table's quoted name and columns, in the
/// order of [`RemoteQuery::joins`].
pub fn select(
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
) -> Result<String, String> {
    sql_text::select_limit(
        &mut Pg,
        q,
        table,
        columns,
        joined,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |_, g, from, all| grouped(q, g, from, all),
    )
}

/// `SELECT keys, aggregates FROM table [WHERE …] GROUP BY keys`: sums of whole numbers are cast
/// to `bigint` (PostgreSQL sums `bigint` as `numeric`), counts are `bigint`; without keys,
/// `HAVING COUNT(*) > 0` (no row for no rows, as M). A row expression with a double among its
/// parts casts every column to `double precision` (a constant that is not whole too); otherwise
/// its whole numbers are cast to `bigint` (an `integer` product overflows at 2^31), the columns
/// and constants of its conditions too, and its decimals stay exact `numeric`
/// ([`bicraft_data::connect::RowExpr::sql_typed`]).
fn grouped(q: &RemoteQuery, g: &Grouping, table: &str, columns: &[RemoteColumn]) -> Result<String, String> {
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
                    format!("CAST(SUM({}) AS bigint)", ident(&c.name))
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
                    (RowKind::Double, _) => format!("CAST({} AS double precision)", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS bigint)", ident(c)),
                };
                let real = |x: f64| format!("CAST({x} AS double precision)");
                let int = |n: i64| format!("CAST({n} AS bigint)");
                let units = |e: &str| format!("CAST(CAST(({e}) * 10000 AS bigint) AS double precision)");
                let whole = |e: &str| format!("CAST({e} AS bigint)");
                let w = RowSql {
                    ident: &ident,
                    value: &value,
                    real: &real,
                    double_product: "",
                    units: &units,
                    whole: &whole,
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
    sql_text::grouped(&mut Pg, q, &g.keys, table, items, "COUNT(*)")
}

/// A native query as a derived table, so the steps that fold after it read from it: on lines of
/// its own, so a comment ending the query does not swallow the closing parenthesis.
pub fn derived(query: &str) -> String {
    format!("(\n{query}\n) AS {}", ident("_"))
}

/// The columns of a table, without rows (only described, never run).
pub fn columns(table: &str) -> String {
    format!("SELECT * FROM {table} LIMIT 0")
}

/// The tables, partitioned tables, foreign tables, views and materialized views the user may
/// read, outside the system schemas and without the partitions of a partitioned table.
pub const OBJECTS: &str = "SELECT n.nspname, c.relname, c.relkind::text FROM pg_catalog.pg_class AS c \
     JOIN pg_catalog.pg_namespace AS n ON n.oid = c.relnamespace \
     WHERE c.relkind IN ('r', 'p', 'f', 'v', 'm') AND NOT c.relispartition \
     AND n.nspname <> 'information_schema' AND n.nspname NOT LIKE 'pg\\_%' \
     AND has_table_privilege(c.oid, 'SELECT') ORDER BY 1, 2";

/// Every foreign key of the database, a row per key column in key order: its name, the
/// holding table's schema and name, the column, the referenced table's schema and name and the
/// referenced column. A partition's copy of its parent's key is left out (`conparentid`).
pub const FOREIGN_KEYS: &str = "SELECT c.conname, n.nspname, t.relname, a.attname, rn.nspname, rt.relname, ra.attname \
     FROM pg_catalog.pg_constraint AS c \
     CROSS JOIN LATERAL unnest(c.conkey, c.confkey) WITH ORDINALITY AS k(col, refcol, pos) \
     JOIN pg_catalog.pg_class AS t ON t.oid = c.conrelid \
     JOIN pg_catalog.pg_namespace AS n ON n.oid = t.relnamespace \
     JOIN pg_catalog.pg_attribute AS a ON a.attrelid = c.conrelid AND a.attnum = k.col \
     JOIN pg_catalog.pg_class AS rt ON rt.oid = c.confrelid \
     JOIN pg_catalog.pg_namespace AS rn ON rn.oid = rt.relnamespace \
     JOIN pg_catalog.pg_attribute AS ra ON ra.attrelid = c.confrelid AND ra.attnum = k.refcol \
     WHERE c.contype = 'f' AND c.conparentid = 0 ORDER BY n.nspname, t.relname, c.conname, k.pos";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{column, oid};
    use bicraft_data::connect::{Aggregate, Join, JoinKey, SortKey};

    fn cols() -> Vec<RemoteColumn> {
        vec![
            column("id", oid::INT4),
            column("na\"me", oid::TEXT),
            column("day", oid::DATE),
            column("big", oid::INT8),
        ]
    }

    #[test]
    fn selects_fold_filters_sorts_and_limits() {
        let q = RemoteQuery {
            table: vec!["public".into(), "t".into()],
            columns: Some(vec!["day".into(), "id".into()]),
            filter: vec![
                Pred::Compare {
                    column: "id".into(),
                    op: CmpOp::Ne,
                    value: Literal::Int(-3),
                },
                Pred::And(vec![
                    Pred::NotNull("day".into()),
                    Pred::Compare {
                        column: "day".into(),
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
                    values: vec![
                        Literal::Text("O'Brien".into()),
                        Literal::Text("a\\'; DROP TABLE t; --".into()),
                    ],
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
            select(&q, "\"public\".\"t\"", &cols(), &[]).unwrap(),
            "SELECT \"day\", \"id\" FROM \"public\".\"t\" WHERE (\"id\" <> -3 OR \"id\" IS NULL) \
             AND \"day\" IS NOT NULL AND \"day\" >= make_date(2026, 1, 2) AND \"na\"\"me\" COLLATE \"C\" IN \
             ('O''Brien', E'a\\\\''; DROP TABLE t; --') ORDER BY \"day\" DESC NULLS LAST, \"id\" ASC NULLS FIRST LIMIT 10"
        );
        let nul = RemoteQuery {
            filter: vec![Pred::Compare {
                column: "id".into(),
                op: CmpOp::Eq,
                value: Literal::Text("a\0".into()),
            }],
            ..Default::default()
        };
        assert!(select(&nul, "t", &cols(), &[]).is_err());
        let missing = RemoteQuery {
            columns: Some(vec!["nope".into()]),
            ..Default::default()
        };
        assert!(select(&missing, "t", &cols(), &[]).is_err());
        assert_eq!(path(&["a\"", "b"]), "\"a\"\"\".\"b\"");
    }

    #[test]
    fn groups_and_joins() {
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        let q = RemoteQuery {
            columns: Some(vec!["id".into(), "big".into()]),
            filter: vec![Pred::NotNull("id".into())],
            group: Some(Grouping {
                keys: vec!["cname".into()],
                aggregates: vec![
                    agg("s", AggFn::Sum("big".into())),
                    agg("lo", AggFn::Min("day".into())),
                    agg("n", AggFn::Count("id".into())),
                    agg("r", AggFn::Rows),
                ],
            }),
            joins: vec![Join {
                table: vec!["public".into(), "c".into()],
                filter: vec![Pred::NotNull("cid".into())],
                keys: vec![JoinKey {
                    left: "id".into(),
                    right: "cid".into(),
                    alias: "bicraft_join0_key0".into(),
                }],
                columns: vec![("name".into(), "cname".into())],
            }],
            ..Default::default()
        };
        let c = vec![column("cid", oid::INT4), column("name", oid::VARCHAR)];
        assert_eq!(
            select(
                &q,
                "\"public\".\"t\"",
                &cols(),
                &[("\"public\".\"c\"".into(), c.clone())]
            )
            .unwrap(),
            "SELECT \"cname\", CAST(SUM(\"big\") AS bigint) AS \"s\", MIN(\"day\") AS \"lo\", COUNT(\"id\") AS \"n\", \
             COUNT(*) AS \"r\" FROM \"public\".\"t\" LEFT JOIN (SELECT \"cid\" AS \"bicraft_join0_key0\", \"name\" AS \
             \"cname\" FROM \"public\".\"c\" WHERE \"cid\" IS NOT NULL) AS \"bicraft_join0\" ON \"id\" = \
             \"bicraft_join0_key0\" WHERE \"id\" IS NOT NULL GROUP BY \"cname\""
        );
        let all = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: vec![agg("s", AggFn::Sum("id".into()))],
            }),
            ..Default::default()
        };
        assert_eq!(
            select(&all, "t", &cols(), &[]).unwrap(),
            "SELECT CAST(SUM(\"id\") AS bigint) AS \"s\" FROM t HAVING COUNT(*) > 0"
        );
        assert!(select(&q, "t", &cols(), &[]).is_err());
    }
}
