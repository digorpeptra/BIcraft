//! MySQL SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation.
//!
//! Identifiers are in backticks (a backtick doubled inside). Constants are written so that they
//! read the same whatever the session's `sql_mode` says (`ANSI_QUOTES`,
//! `NO_BACKSLASH_ESCAPES`): numbers, `TRUE`/`FALSE`, dates as `DATE 'YYYY-MM-DD'`, text as a
//! hexadecimal literal of its UTF-8 bytes with the `_utf8mb4` introducer. MySQL sorts nulls
//! first ascending and last descending, M's order, so sorts need no null clause.

use bicraft_data::connect::{
    AggFn, CmpOp, Grouping, ListFn, Literal, Pred, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};

/// `` `name` ``.
pub fn ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// `` `a`.`b` ``.
pub fn path(names: &[&str]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

/// A text literal: `_utf8mb4 X'…'`.
pub fn text_literal(t: &str) -> String {
    let hex: String = t.bytes().map(|b| format!("{b:02X}")).collect();
    format!("_utf8mb4 X'{hex}'")
}

fn literal(v: &Literal) -> Result<String, String> {
    Ok(match v {
        Literal::Logical(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Literal::Int(n) => n.to_string(),
        Literal::Text(t) => text_literal(t),
        Literal::Date { year, month, day } => {
            if !(1..=9999).contains(year) {
                return Err(format!("the year {year} is outside MySQL's dates"));
            }
            format!("DATE '{year:04}-{month:02}-{day:02}'")
        }
    })
}

/// A predicate in M semantics as SQL: a SQL comparison with `NULL` excludes the row, which
/// matches M except for `<>`, where M keeps nulls.
fn predicate(p: &Pred) -> Result<String, String> {
    Ok(match p {
        Pred::IsNull(c) => format!("{} IS NULL", ident(c)),
        Pred::NotNull(c) => format!("{} IS NOT NULL", ident(c)),
        Pred::And(v) => {
            let parts: Vec<String> = v.iter().map(predicate).collect::<Result<_, _>>()?;
            format!("({})", parts.join(" AND "))
        }
        Pred::In { column, values } => {
            let vs: Vec<String> = values.iter().map(literal).collect::<Result<_, _>>()?;
            if vs.is_empty() {
                "FALSE".to_string()
            } else {
                format!("{} IN ({})", ident(column), vs.join(", "))
            }
        }
        Pred::Compare { column, op, value } => {
            let c = ident(column);
            let v = literal(value)?;
            match op {
                CmpOp::Eq => format!("{c} = {v}"),
                CmpOp::Ne => format!("({c} <> {v} OR {c} IS NULL)"),
                CmpOp::Lt => format!("{c} < {v}"),
                CmpOp::Le => format!("{c} <= {v}"),
                CmpOp::Gt => format!("{c} > {v}"),
                CmpOp::Ge => format!("{c} >= {v}"),
            }
        }
    })
}

/// ` WHERE a AND b …` (top-level conjunctions flattened), or nothing.
fn where_clause(filter: &[Pred]) -> Result<String, String> {
    if filter.is_empty() {
        return Ok(String::new());
    }
    fn flat<'p>(p: &'p Pred, out: &mut Vec<&'p Pred>) {
        match p {
            Pred::And(v) => v.iter().for_each(|p| flat(p, out)),
            other => out.push(other),
        }
    }
    let mut atoms = Vec::new();
    filter.iter().for_each(|p| flat(p, &mut atoms));
    let parts: Vec<String> = atoms.into_iter().map(predicate).collect::<Result<_, _>>()?;
    Ok(format!(" WHERE {}", parts.join(" AND ")))
}

fn find<'c>(columns: &'c [RemoteColumn], n: &str) -> Result<&'c RemoteColumn, String> {
    columns
        .iter()
        .find(|c| c.name == n)
        .ok_or_else(|| format!("The column '{n}' of the table wasn't found."))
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
    if joined.len() != q.joins.len() {
        return Err("a joined table is missing".into());
    }
    let mut added: Vec<RemoteColumn> = Vec::new();
    let mut from = table.to_string();
    for (i, (j, (name, cols))) in q.joins.iter().zip(joined).enumerate() {
        let mut items: Vec<String> = Vec::new();
        for k in &j.keys {
            items.push(format!(
                "{} AS {}",
                ident(&find(cols, &k.right)?.name),
                ident(&k.alias)
            ));
        }
        for (c, n) in &j.columns {
            let mut col = find(cols, c)?.clone();
            items.push(format!("{} AS {}", ident(&col.name), ident(n)));
            col.name.clone_from(n);
            added.push(col);
        }
        let on: Vec<String> = j
            .keys
            .iter()
            .map(|k| format!("{} = {}", ident(&k.left), ident(&k.alias)))
            .collect();
        from.push_str(&format!(
            " LEFT JOIN (SELECT {} FROM {name}{}) AS {} ON {}",
            items.join(", "),
            where_clause(&j.filter)?,
            ident(&format!("bicraft_join{i}")),
            on.join(" AND ")
        ));
    }
    let all: Vec<RemoteColumn> = columns.iter().chain(&added).cloned().collect();
    if let Some(g) = &q.group {
        return grouped(q, g, &from, &all);
    }
    let mut list: Vec<String> = match &q.columns {
        None => all.iter().map(|c| ident(&c.name)).collect(),
        Some(names) if names.is_empty() => all.iter().map(|c| ident(&c.name)).collect(),
        Some(names) => names
            .iter()
            .map(|n| find(&all, n).map(|c| ident(&c.name)))
            .collect::<Result<_, _>>()?,
    };
    if q.columns.as_ref().is_some_and(|c| !c.is_empty()) && !q.joins.is_empty() {
        list.extend(added.iter().map(|c| ident(&c.name)));
    }
    let mut sql = format!(
        "SELECT {} FROM {from}",
        if list.is_empty() {
            "*".to_string()
        } else {
            list.join(", ")
        }
    );
    sql.push_str(&where_clause(&q.filter)?);
    if !q.sort.is_empty() {
        let keys: Vec<String> = q
            .sort
            .iter()
            .map(|k| {
                format!(
                    "{} {}",
                    ident(&k.column),
                    if k.descending { "DESC" } else { "ASC" }
                )
            })
            .collect();
        sql.push_str(" ORDER BY ");
        sql.push_str(&keys.join(", "));
    }
    if let Some(n) = q.limit {
        sql.push_str(&format!(" LIMIT {n}"));
    }
    Ok(sql)
}

/// `SELECT keys, aggregates FROM table [WHERE …] GROUP BY keys`: sums of whole numbers are cast
/// to `SIGNED` (MySQL sums integers as `DECIMAL`); without keys, `HAVING COUNT(*) > 0` (no row
/// for no rows, as M). In a row expression, a product with a double among its parts starts from
/// the double `1e0`, so every step is a double; whole numbers are cast to `SIGNED` (an
/// `UNSIGNED` factor would make the product unsigned, failing on a negative) and decimals stay
/// exact ([`bicraft_data::connect::RowExpr::sql`]).
fn grouped(q: &RemoteQuery, g: &Grouping, table: &str, columns: &[RemoteColumn]) -> Result<String, String> {
    let mut items: Vec<String> = Vec::new();
    for k in &g.keys {
        items.push(ident(&find(columns, k)?.name));
    }
    for a in &g.aggregates {
        let e = match &a.function {
            AggFn::Sum(c) => {
                let c = find(columns, c)?;
                if matches!(
                    c.ty,
                    RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64
                ) {
                    format!("CAST(SUM({}) AS SIGNED)", ident(&c.name))
                } else {
                    format!("SUM({})", ident(&c.name))
                }
            }
            AggFn::Min(c) => format!("MIN({})", ident(&find(columns, c)?.name)),
            AggFn::Max(c) => format!("MAX({})", ident(&find(columns, c)?.name)),
            AggFn::Count(c) => format!("COUNT({})", ident(&find(columns, c)?.name)),
            AggFn::Rows => "COUNT(*)".to_string(),
            AggFn::Row(f, e) => {
                let kind = e
                    .kind(&|c| columns.iter().find(|x| x.name == c).map(|x| x.ty))
                    .ok_or("a row expression the source would not compute as the model does")?;
                // whole numbers as `SIGNED` (an `UNSIGNED` one would make a product or a
                // negation unsigned, failing on a negative); a product of doubles starts from `1e0`
                let value = |c: &str, ty: RemoteType, _: RowKind| match ty {
                    RemoteType::Decimal | RemoteType::Double => ident(c),
                    _ => format!("CAST({} AS SIGNED)", ident(c)),
                };
                let real = |x: f64| format!("{x}e0");
                let w = RowSql {
                    ident: &ident,
                    value: &value,
                    real: &real,
                    double_product: "1e0 * ",
                };
                let e = format!("{}({})", f.sql(), e.sql(kind, columns, &w)?);
                if kind == RowKind::Whole && *f == ListFn::Sum {
                    format!("CAST({e} AS SIGNED)")
                } else {
                    e
                }
            }
        };
        items.push(format!("{e} AS {}", ident(&a.name)));
    }
    if items.is_empty() {
        items.push("COUNT(*)".to_string());
    }
    let mut sql = format!("SELECT {} FROM {table}", items.join(", "));
    sql.push_str(&where_clause(&q.filter)?);
    if g.keys.is_empty() {
        sql.push_str(" HAVING COUNT(*) > 0");
    } else {
        let keys: Vec<String> = g.keys.iter().map(|k| ident(k)).collect();
        sql.push_str(&format!(" GROUP BY {}", keys.join(", ")));
    }
    Ok(sql)
}

/// The columns of a table, without rows.
pub fn columns(table: &str) -> String {
    format!("SELECT * FROM {table} LIMIT 0")
}

/// The tables and views the user may see in every database but MySQL's own
/// (`ReturnSingleDatabase = false`, the default).
pub const OBJECTS: &str = "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES \
     WHERE TABLE_SCHEMA NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys') ORDER BY 1, 2";

/// The tables and views of the connection's database (`ReturnSingleDatabase = true`).
pub const OBJECTS_ONE: &str = "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES \
     WHERE TABLE_SCHEMA = DATABASE() ORDER BY 1, 2";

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
            table: vec!["shop.t".into()],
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
                    column: "na`me".into(),
                    values: vec![Literal::Text("O'B\\é".into()), Literal::Logical(true)],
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
            select(&q, "`shop`.`t`", &cols(), &[]).unwrap(),
            "SELECT `day`, `id` FROM `shop`.`t` WHERE (`id` <> -3 OR `id` IS NULL) AND `day` IS NOT NULL \
             AND `day` >= DATE '2026-01-02' AND `na``me` IN (_utf8mb4 X'4F27425CC3A9', TRUE) \
             ORDER BY `day` DESC, `id` ASC LIMIT 10"
        );
        let ancient = RemoteQuery {
            filter: vec![Pred::Compare {
                column: "day".into(),
                op: CmpOp::Eq,
                value: Literal::Date {
                    year: 0,
                    month: 1,
                    day: 1,
                },
            }],
            ..Default::default()
        };
        assert!(select(&ancient, "t", &cols(), &[]).is_err());
        let missing = RemoteQuery {
            columns: Some(vec!["nope".into()]),
            ..Default::default()
        };
        assert!(select(&missing, "t", &cols(), &[]).is_err());
        assert_eq!(path(&["a`", "b"]), "`a```.`b`");
    }

    #[test]
    fn groups_and_joins() {
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        let q = RemoteQuery {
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
                table: vec!["shop.c".into()],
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
        let c = vec![col("cid", RemoteType::Int32), col("name", RemoteType::Text)];
        assert_eq!(
            select(&q, "`shop`.`t`", &cols(), &[("`shop`.`c`".into(), c)]).unwrap(),
            "SELECT `cname`, CAST(SUM(`big`) AS SIGNED) AS `s`, MIN(`day`) AS `lo`, COUNT(`id`) AS `n`, \
             COUNT(*) AS `r` FROM `shop`.`t` LEFT JOIN (SELECT `cid` AS `bicraft_join0_key0`, `name` AS \
             `cname` FROM `shop`.`c` WHERE `cid` IS NOT NULL) AS `bicraft_join0` ON `id` = \
             `bicraft_join0_key0` WHERE `id` IS NOT NULL GROUP BY `cname`"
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
            "SELECT CAST(SUM(`id`) AS SIGNED) AS `s` FROM t HAVING COUNT(*) > 0"
        );
        assert!(select(&q, "t", &cols(), &[]).is_err());
    }
}
