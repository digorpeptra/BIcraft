//! Snowflake SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation.
//!
//! Identifiers are quoted with double quotes (a double quote doubled inside), so names keep
//! their case. Text and number literals are bind variables (`?`, sent in the request's
//! `bindings` with their type, `TEXT` or `FIXED`), never spliced into the text; a date is a text
//! binding read by `TO_DATE(?, 'YYYY-MM-DD')`; a logical is `TRUE` or `FALSE`.

use bicraft_data::connect::{
    AggFn, CmpOp, Grouping, Join, Literal, Pred, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};
use serde_json::{Map, Value, json};

/// A statement and its bind variables (`(type, value)`, numbered from 1 in order).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub sql: String,
    pub bindings: Vec<(String, String)>,
}

impl Statement {
    pub(crate) fn plain(sql: impl Into<String>) -> Self {
        Self {
            sql: sql.into(),
            bindings: Vec::new(),
        }
    }

    fn bind(&mut self, ty: &str, value: String) -> &'static str {
        self.bindings.push((ty.to_string(), value));
        "?"
    }

    /// The request's `bindings` object: `{"1": {"type": "TEXT", "value": "…"}, …}`.
    pub(crate) fn bindings_json(&self) -> Value {
        let mut m = Map::new();
        for (i, (ty, v)) in self.bindings.iter().enumerate() {
            m.insert((i + 1).to_string(), json!({"type": ty, "value": v}));
        }
        Value::Object(m)
    }
}

/// `"name"`.
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `"a"."b"."c"`.
pub(crate) fn path(names: &[String]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

fn literal(st: &mut Statement, v: &Literal) -> String {
    match v {
        Literal::Logical(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Literal::Int(n) => st.bind("FIXED", n.to_string()).to_string(),
        Literal::Text(t) => st.bind("TEXT", t.clone()).to_string(),
        Literal::Date { year, month, day } => {
            let p = st.bind("TEXT", format!("{year:04}-{month:02}-{day:02}"));
            format!("TO_DATE({p}, 'YYYY-MM-DD')")
        }
    }
}

/// A predicate in M semantics (`Pred`) as SQL: SQL `NULL` comparisons exclude the row, which
/// matches M except for `<>`, where M keeps nulls.
fn predicate(st: &mut Statement, p: &Pred) -> String {
    match p {
        Pred::IsNull(c) => format!("{} IS NULL", ident(c)),
        Pred::NotNull(c) => format!("{} IS NOT NULL", ident(c)),
        Pred::And(v) => {
            let parts: Vec<String> = v.iter().map(|p| predicate(st, p)).collect();
            format!("({})", parts.join(" AND "))
        }
        Pred::In { column, values } => {
            let c = ident(column);
            let vs: Vec<String> = values.iter().map(|v| literal(st, v)).collect();
            if vs.is_empty() {
                "FALSE".to_string()
            } else {
                format!("{c} IN ({})", vs.join(", "))
            }
        }
        Pred::Compare { column, op, value } => {
            let c = ident(column);
            let v = literal(st, value);
            match op {
                CmpOp::Eq => format!("{c} = {v}"),
                CmpOp::Ne => format!("({c} <> {v} OR {c} IS NULL)"),
                CmpOp::Lt => format!("{c} < {v}"),
                CmpOp::Le => format!("{c} <= {v}"),
                CmpOp::Gt => format!("{c} > {v}"),
                CmpOp::Ge => format!("{c} >= {v}"),
            }
        }
    }
}

/// `SELECT … FROM "database"."schema"."table" [WHERE …] [LIMIT n]`; `columns` are those a
/// grouping's row expressions may read ([`RemoteQuery::row_columns`]).
pub fn select(q: &RemoteQuery, columns: &[RemoteColumn]) -> Result<Statement, String> {
    let mut st = Statement::plain("");
    let cols = match (&q.group, &q.columns) {
        (Some(g), _) => group_list(g, columns)?,
        (None, None) => "*".to_string(),
        (None, Some(c)) if c.is_empty() => "*".to_string(),
        (None, Some(c)) => c.iter().map(|n| ident(n)).collect::<Vec<_>>().join(", "),
    };
    // a join's columns after the table's
    let added: Vec<String> = q
        .joins
        .iter()
        .flat_map(|j| j.columns.iter().map(|(_, n)| ident(n)))
        .collect();
    let cols = if q.group.is_none() && !added.is_empty() {
        format!("{cols}, {}", added.join(", "))
    } else {
        cols
    };
    let mut sql = format!("SELECT {cols} FROM {}", path(&q.table));
    for (i, j) in q.joins.iter().enumerate() {
        sql.push_str(&join(&mut st, i, j));
    }
    if !q.filter.is_empty() {
        // Top-level conjunctions are flattened into the WHERE list.
        fn flat<'p>(p: &'p Pred, out: &mut Vec<&'p Pred>) {
            match p {
                Pred::And(v) => v.iter().for_each(|p| flat(p, out)),
                other => out.push(other),
            }
        }
        let mut atoms = Vec::new();
        q.filter.iter().for_each(|p| flat(p, &mut atoms));
        let parts: Vec<String> = atoms.iter().map(|p| predicate(&mut st, p)).collect();
        sql.push_str(" WHERE ");
        sql.push_str(&parts.join(" AND "));
    }
    if let Some(g) = &q.group {
        sql.push_str(&group_tail(g));
    } else if let Some(n) = q.limit {
        sql.push_str(&format!(" LIMIT {n}"));
    }
    st.sql = sql;
    Ok(st)
}

/// ` LEFT JOIN (SELECT key AS alias, …, column AS name, … FROM table WHERE …) AS j ON left =
/// alias …`: the joined table's columns under their new names, its keys under names no other
/// column has, so no reference is ambiguous.
fn join(st: &mut Statement, i: usize, j: &Join) -> String {
    let mut items: Vec<String> = j
        .keys
        .iter()
        .map(|k| format!("{} AS {}", ident(&k.right), ident(&k.alias)))
        .collect();
    items.extend(
        j.columns
            .iter()
            .map(|(c, n)| format!("{} AS {}", ident(c), ident(n))),
    );
    let mut inner = format!("SELECT {} FROM {}", items.join(", "), path(&j.table));
    if !j.filter.is_empty() {
        let parts: Vec<String> = j.filter.iter().map(|p| predicate(st, p)).collect();
        inner.push_str(" WHERE ");
        inner.push_str(&parts.join(" AND "));
    }
    let on: Vec<String> = j
        .keys
        .iter()
        .map(|k| format!("{} = {}", ident(&k.left), ident(&k.alias)))
        .collect();
    format!(
        " LEFT JOIN ({inner}) AS {} ON {}",
        ident(&format!("bicraft_join{i}")),
        on.join(" AND ")
    )
}

/// The select list of a grouping: the keys, then each aggregate under its name. A row
/// expression ([`AggFn::Row`]) over `columns` computes in Snowflake's exact `NUMBER` (whole
/// numbers and decimals, no overflow below 38 digits), or in `DOUBLE` when a double is among its
/// parts: then every column and constant is cast to `DOUBLE` (a constant such as `2.5` is a
/// `NUMBER(2, 1)` in Snowflake).
fn group_list(g: &Grouping, columns: &[RemoteColumn]) -> Result<String, String> {
    let mut items: Vec<String> = g.keys.iter().map(|k| ident(k)).collect();
    for a in &g.aggregates {
        let e = match &a.function {
            AggFn::Sum(c) => format!("SUM({})", ident(c)),
            AggFn::Min(c) => format!("MIN({})", ident(c)),
            AggFn::Max(c) => format!("MAX({})", ident(c)),
            AggFn::Count(c) => format!("COUNT({})", ident(c)),
            AggFn::Rows => "COUNT(*)".to_string(),
            AggFn::Row(f, e) => {
                let kind = e
                    .kind(&|c| columns.iter().find(|x| x.name == c).map(|x| x.ty))
                    .ok_or("a row expression the source would not compute as the model does")?;
                let value = |c: &str, _: RemoteType, kind: RowKind| match kind {
                    RowKind::Double => format!("CAST({} AS DOUBLE)", ident(c)),
                    _ => ident(c),
                };
                let real = |x: f64| format!("CAST({x:e} AS DOUBLE)");
                let w = RowSql {
                    ident: &ident,
                    value: &value,
                    real: &real,
                    double_product: "",
                };
                format!("{}({})", f.sql(), e.sql(kind, columns, &w)?)
            }
        };
        items.push(format!("{e} AS {}", ident(&a.name)));
    }
    Ok(if items.is_empty() {
        "COUNT(*)".to_string()
    } else {
        items.join(", ")
    })
}

/// `GROUP BY` the keys; without keys, no row for no rows (as M's `Table.Group`).
fn group_tail(g: &Grouping) -> String {
    if g.keys.is_empty() {
        " HAVING COUNT(*) > 0".to_string()
    } else {
        let keys: Vec<String> = g.keys.iter().map(|k| ident(k)).collect();
        format!(" GROUP BY {}", keys.join(", "))
    }
}

/// A statement as View native query shows it: the SQL, then one comment line per bind variable
/// (`-- ?1 = 2024 (FIXED)`), as the values are sent apart from the text.
pub fn native_text(st: &Statement) -> String {
    let mut out = st.sql.clone();
    for (i, (ty, v)) in st.bindings.iter().enumerate() {
        out.push_str(&format!(
            "\n-- ?{} = {} ({ty})",
            i + 1,
            v.replace(['\r', '\n'], " ")
        ));
    }
    out
}

/// The columns of a table, without rows (the result metadata names and types them).
pub(crate) fn columns(table: &[String]) -> Statement {
    Statement::plain(format!("SELECT * FROM {} LIMIT 0", path(table)))
}

pub(crate) fn databases() -> Statement {
    Statement::plain("SHOW DATABASES")
}

pub(crate) fn schemas(database: &str) -> Statement {
    Statement::plain(format!("SHOW SCHEMAS IN DATABASE {}", ident(database)))
}

/// Tables and views of a schema, with their kind.
pub(crate) fn tables(database: &str, schema: &str) -> Statement {
    let mut st = Statement::plain("");
    let p = st.bind("TEXT", schema.to_string());
    st.sql = format!(
        "SELECT TABLE_NAME, TABLE_TYPE FROM {}.INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA = {p} ORDER BY TABLE_NAME",
        ident(database)
    );
    st
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`select`] of a query without row expressions.
    pub(super) fn sel(q: &RemoteQuery) -> Statement {
        select(q, &[]).unwrap()
    }

    const Q: &str = "q\"ty";

    fn grouping(keys: &[&str]) -> Grouping {
        use bicraft_data::connect::Aggregate;
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        Grouping {
            keys: keys.iter().map(|k| k.to_string()).collect(),
            aggregates: vec![
                agg("s", AggFn::Sum(Q.into())),
                agg("lo", AggFn::Min(Q.into())),
                agg("hi", AggFn::Max(Q.into())),
                agg("n", AggFn::Count(Q.into())),
                agg("r", AggFn::Rows),
            ],
        }
    }

    #[test]
    fn grouped_statements() {
        let mut g = q(Some(&["REGION", Q]), vec![], None);
        g.group = Some(grouping(&["REGION"]));
        g.filter = vec![Pred::Compare {
            column: Q.into(),
            op: CmpOp::Ge,
            value: Literal::Int(3),
        }];
        assert_eq!(
            sel(&g).sql,
            "SELECT \"REGION\", SUM(\"q\"\"ty\") AS \"s\", MIN(\"q\"\"ty\") AS \"lo\", MAX(\"q\"\"ty\") AS \"hi\", \
             COUNT(\"q\"\"ty\") AS \"n\", COUNT(*) AS \"r\" FROM \"SALES\".\"PUBLIC\".\"v\"\"x\" WHERE \"q\"\"ty\" >= ? \
             GROUP BY \"REGION\""
        );
        g.group = Some(grouping(&[]));
        assert!(
            sel(&g)
                .sql
                .ends_with(" WHERE \"q\"\"ty\" >= ? HAVING COUNT(*) > 0")
        );
    }

    fn q(columns: Option<&[&str]>, filter: Vec<Pred>, limit: Option<u64>) -> RemoteQuery {
        RemoteQuery {
            table: vec!["SALES".into(), "PUBLIC".into(), "v\"x".into()],
            columns: columns.map(|c| c.iter().map(|s| s.to_string()).collect()),
            filter,
            limit,
            ..Default::default()
        }
    }

    #[test]
    fn select_statements() {
        let s = sel(&q(None, vec![], None));
        assert_eq!(s.sql, "SELECT * FROM \"SALES\".\"PUBLIC\".\"v\"\"x\"");
        assert!(s.bindings.is_empty());
        let s = sel(&q(
            Some(&["ID", "D"]),
            vec![
                Pred::Compare {
                    column: "STATUS".into(),
                    op: CmpOp::Ne,
                    value: Literal::Text("x' OR 1=1 --".into()),
                },
                Pred::And(vec![
                    Pred::NotNull("D".into()),
                    Pred::Compare {
                        column: "D".into(),
                        op: CmpOp::Ge,
                        value: Literal::Date {
                            year: 2026,
                            month: 1,
                            day: 2,
                        },
                    },
                    Pred::Compare {
                        column: "OK".into(),
                        op: CmpOp::Eq,
                        value: Literal::Logical(true),
                    },
                    Pred::Compare {
                        column: "N".into(),
                        op: CmpOp::Lt,
                        value: Literal::Int(-3),
                    },
                ]),
            ],
            Some(10),
        ));
        assert_eq!(
            s.sql,
            "SELECT \"ID\", \"D\" FROM \"SALES\".\"PUBLIC\".\"v\"\"x\" WHERE (\"STATUS\" <> ? OR \"STATUS\" IS NULL) \
             AND \"D\" IS NOT NULL AND \"D\" >= TO_DATE(?, 'YYYY-MM-DD') AND \"OK\" = TRUE AND \"N\" < ? LIMIT 10"
        );
        assert_eq!(
            s.bindings_json(),
            json!({
                "1": {"type": "TEXT", "value": "x' OR 1=1 --"},
                "2": {"type": "TEXT", "value": "2026-01-02"},
                "3": {"type": "FIXED", "value": "-3"},
            })
        );
        assert_eq!(
            native_text(&s).lines().skip(1).collect::<Vec<_>>(),
            [
                "-- ?1 = x' OR 1=1 -- (TEXT)",
                "-- ?2 = 2026-01-02 (TEXT)",
                "-- ?3 = -3 (FIXED)"
            ]
        );
    }

    #[test]
    fn navigation_statements() {
        assert_eq!(schemas("my\"db").sql, "SHOW SCHEMAS IN DATABASE \"my\"\"db\"");
        let t = tables("DB", "PUBLIC");
        assert!(
            t.sql
                .contains("FROM \"DB\".INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA = ?"),
            "{}",
            t.sql
        );
        assert_eq!(t.bindings, [("TEXT".to_string(), "PUBLIC".to_string())]);
        assert_eq!(
            columns(&["a".into(), "b".into()]).sql,
            "SELECT * FROM \"a\".\"b\" LIMIT 0"
        );
    }
}

#[cfg(test)]
mod join_tests {
    use super::tests::sel;
    use super::*;
    use bicraft_data::connect::{Aggregate, JoinKey};

    fn query() -> RemoteQuery {
        RemoteQuery {
            table: vec!["SALES".into(), "PUBLIC".into(), "ORDERS".into()],
            columns: Some(vec!["CUST".into(), "AMT".into()]),
            filter: vec![Pred::In {
                column: "REGION".into(),
                values: vec![
                    Literal::Text("O'Brien \"q\"".into()),
                    Literal::Text("x' OR 1=1 --".into()),
                    Literal::Text("é😀".into()),
                ],
            }],
            group: Some(Grouping {
                keys: vec!["REGION".into()],
                aggregates: vec![Aggregate {
                    name: "s".into(),
                    function: AggFn::Sum("AMT".into()),
                }],
            }),
            joins: vec![Join {
                table: vec!["SALES".into(), "PUBLIC".into(), "CUSTOMERS".into()],
                filter: vec![
                    Pred::NotNull("CID".into()),
                    Pred::Compare {
                        column: "CID".into(),
                        op: CmpOp::Gt,
                        value: Literal::Int(0),
                    },
                ],
                keys: vec![JoinKey {
                    left: "CUST".into(),
                    right: "CID".into(),
                    alias: "bicraft_join0_key0".into(),
                }],
                columns: vec![("RE\"GION".into(), "REGION".into())],
            }],
            ..Default::default()
        }
    }

    #[test]
    fn in_lists_and_joins_bind_every_value() {
        let st = sel(&query());
        assert_eq!(
            st.sql,
            "SELECT \"REGION\", SUM(\"AMT\") AS \"s\" FROM \"SALES\".\"PUBLIC\".\"ORDERS\" LEFT JOIN \
             (SELECT \"CID\" AS \"bicraft_join0_key0\", \"RE\"\"GION\" AS \"REGION\" FROM \"SALES\".\"PUBLIC\".\"CUSTOMERS\" \
             WHERE \"CID\" IS NOT NULL AND \"CID\" > ?) AS \"bicraft_join0\" ON \"CUST\" = \"bicraft_join0_key0\" \
             WHERE \"REGION\" IN (?, ?, ?) GROUP BY \"REGION\""
        );
        // the join's value first, as the text binds them in order; text never in the statement
        let values: Vec<&str> = st.bindings.iter().map(|(_, v)| v.as_str()).collect();
        assert_eq!(values, ["0", "O'Brien \"q\"", "x' OR 1=1 --", "é😀"]);
        assert!(!st.sql.contains("OR 1=1"));
        let rows = sel(&RemoteQuery {
            group: None,
            ..query()
        });
        assert!(rows.sql.starts_with(
            "SELECT \"CUST\", \"AMT\", \"REGION\" FROM \"SALES\".\"PUBLIC\".\"ORDERS\" LEFT JOIN "
        ));
    }
}
