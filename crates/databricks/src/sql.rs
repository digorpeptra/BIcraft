//! Databricks SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation.
//!
//! Identifiers are quoted with backticks (a backtick doubled inside); every literal is a named
//! parameter marker (`:p0`) sent in the request's `parameters`, never spliced into the text, so
//! no value can change the statement.

use bicraft_data::connect::{
    AggFn, CmpOp, Grouping, Join, Literal, Pred, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};
use serde_json::{Value, json};

/// A statement and its parameters (`{name, value, type}` as the API takes them).
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub sql: String,
    pub parameters: Vec<Value>,
}

impl Statement {
    pub(crate) fn plain(sql: impl Into<String>) -> Self {
        Self {
            sql: sql.into(),
            parameters: Vec::new(),
        }
    }

    fn param(&mut self, value: String, ty: &str) -> String {
        let name = format!("p{}", self.parameters.len());
        self.parameters
            .push(json!({"name": name, "value": value, "type": ty}));
        format!(":{name}")
    }
}

/// `` `name` ``.
pub fn ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// `` `a`.`b`.`c` ``.
pub(crate) fn path(names: &[String]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

fn literal(st: &mut Statement, v: &Literal) -> String {
    match v {
        Literal::Logical(b) => st.param(b.to_string(), "BOOLEAN"),
        Literal::Int(n) => st.param(n.to_string(), "BIGINT"),
        Literal::Text(t) => st.param(t.clone(), "STRING"),
        Literal::Date { year, month, day } => st.param(format!("{year:04}-{month:02}-{day:02}"), "DATE"),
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

/// `SELECT … FROM catalog.schema.table [WHERE …] [LIMIT n]`; `columns` are those a grouping's
/// row expressions may read ([`RemoteQuery::row_columns`]).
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
/// expression ([`AggFn::Row`]) over `columns` never computes in Spark's integers, which wrap
/// past their width without ANSI mode: whole columns and constants are cast to
/// `DECIMAL(38,0)` (exact, its sums too), or every column to `DOUBLE` when a double is among its
/// parts; a decimal column stays an exact `DECIMAL`.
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
                let value = |c: &str, ty: RemoteType, kind: RowKind| match (kind, ty) {
                    (RowKind::Double, _) => format!("CAST({} AS DOUBLE)", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS DECIMAL(38,0))", ident(c)),
                };
                let real = |x: f64| format!("CAST({x:e} AS DOUBLE)");
                let int = |n: i64| format!("CAST({n} AS DECIMAL(38,0))");
                let w = RowSql {
                    ident: &ident,
                    value: &value,
                    real: &real,
                    double_product: "",
                };
                format!("{}({})", f.sql(), e.sql_typed(kind, columns, &w, &int)?)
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

/// A statement as View native query shows it: the SQL, then one comment line per parameter
/// (`-- :p0 = 2024 (BIGINT)`), as the values are sent apart from the text.
pub fn native_text(st: &Statement) -> String {
    let mut out = st.sql.clone();
    for p in &st.parameters {
        let field = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default();
        out.push_str(&format!(
            "\n-- :{} = {} ({})",
            field("name"),
            field("value").replace(['\r', '\n'], " "),
            field("type")
        ));
    }
    out
}

/// The columns of a table, without rows (the manifest names and types them).
pub(crate) fn columns(table: &[String]) -> Statement {
    Statement::plain(format!("SELECT * FROM {} LIMIT 0", path(table)))
}

pub(crate) fn catalogs() -> Statement {
    Statement::plain("SHOW CATALOGS")
}

pub(crate) fn schemas(catalog: &str) -> Statement {
    Statement::plain(format!("SHOW SCHEMAS IN {}", ident(catalog)))
}

/// Tables and views of a schema, with their kind (Unity Catalog's `information_schema`).
pub(crate) fn tables(catalog: &str, schema: &str) -> Statement {
    let mut st = Statement::plain("");
    let p = st.param(schema.to_string(), "STRING");
    st.sql = format!(
        "SELECT table_name, table_type FROM {}.information_schema.tables WHERE table_schema = {p} ORDER BY table_name",
        ident(catalog)
    );
    st
}

/// Tables and views of a schema without `information_schema` (`hive_metastore`).
pub(crate) fn show_tables(catalog: &str, schema: &str) -> Statement {
    Statement::plain(format!("SHOW TABLES IN {}.{}", ident(catalog), ident(schema)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`select`] of a query without row expressions.
    pub(super) fn sel(q: &RemoteQuery) -> Statement {
        select(q, &[]).unwrap()
    }

    const Q: &str = "q`ty";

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
        let mut g = q(Some(&["region", Q]), vec![], None);
        g.group = Some(grouping(&["region"]));
        assert_eq!(
            sel(&g).sql,
            "SELECT `region`, SUM(`q``ty`) AS `s`, MIN(`q``ty`) AS `lo`, MAX(`q``ty`) AS `hi`, COUNT(`q``ty`) AS `n`, \
             COUNT(*) AS `r` FROM `main`.`comptes`.`v``x` GROUP BY `region`"
        );
        g.group = Some(grouping(&[]));
        assert!(
            sel(&g)
                .sql
                .ends_with("FROM `main`.`comptes`.`v``x` HAVING COUNT(*) > 0")
        );
    }

    fn q(columns: Option<&[&str]>, filter: Vec<Pred>, limit: Option<u64>) -> RemoteQuery {
        RemoteQuery {
            table: vec!["main".into(), "comptes".into(), "v`x".into()],
            columns: columns.map(|c| c.iter().map(|s| s.to_string()).collect()),
            filter,
            limit,
            ..Default::default()
        }
    }

    #[test]
    fn select_statements() {
        let s = sel(&q(None, vec![], None));
        assert_eq!(s.sql, "SELECT * FROM `main`.`comptes`.`v``x`");
        assert!(s.parameters.is_empty());
        let s = sel(&q(
            Some(&["id", "date"]),
            vec![
                Pred::Compare {
                    column: "statut".into(),
                    op: CmpOp::Ne,
                    value: Literal::Text("x' OR 1=1 --".into()),
                },
                Pred::And(vec![
                    Pred::NotNull("date".into()),
                    Pred::Compare {
                        column: "date".into(),
                        op: CmpOp::Ge,
                        value: Literal::Date {
                            year: 2026,
                            month: 1,
                            day: 2,
                        },
                    },
                ]),
            ],
            Some(10),
        ));
        assert_eq!(
            s.sql,
            "SELECT `id`, `date` FROM `main`.`comptes`.`v``x` WHERE (`statut` <> :p0 OR `statut` IS NULL) \
             AND `date` IS NOT NULL AND `date` >= :p1 LIMIT 10"
        );
        assert_eq!(
            s.parameters,
            vec![
                json!({"name": "p0", "value": "x' OR 1=1 --", "type": "STRING"}),
                json!({"name": "p1", "value": "2026-01-02", "type": "DATE"}),
            ]
        );
    }

    #[test]
    fn native_text_lists_the_parameters_after_the_sql() {
        let s = sel(&q(
            Some(&["id"]),
            vec![Pred::Compare {
                column: "id".into(),
                op: CmpOp::Gt,
                value: Literal::Int(5),
            }],
            Some(3),
        ));
        assert_eq!(
            native_text(&s),
            "SELECT `id` FROM `main`.`comptes`.`v``x` WHERE `id` > :p0 LIMIT 3\n-- :p0 = 5 (BIGINT)"
        );
        let s = sel(&q(
            None,
            vec![Pred::Compare {
                column: "t".into(),
                op: CmpOp::Eq,
                value: Literal::Text("a\nb".into()),
            }],
            None,
        ));
        assert!(
            native_text(&s).ends_with("-- :p0 = a b (STRING)"),
            "{}",
            native_text(&s)
        );
    }

    #[test]
    fn navigation_statements() {
        assert_eq!(schemas("ma`in").sql, "SHOW SCHEMAS IN `ma``in`");
        let t = tables("main", "comptes");
        assert!(
            t.sql
                .contains("FROM `main`.information_schema.tables WHERE table_schema = :p0")
        );
        assert_eq!(t.parameters[0]["value"], "comptes");
        assert_eq!(
            columns(&["a".into(), "b".into()]).sql,
            "SELECT * FROM `a`.`b` LIMIT 0"
        );
    }
}

#[cfg(test)]
mod join_tests {
    use super::tests::sel;
    use super::*;
    use bicraft_data::connect::{Aggregate, JoinKey};

    #[test]
    fn in_lists_and_joins_are_parameters() {
        let q = RemoteQuery {
            table: vec!["main".into(), "sales".into(), "orders".into()],
            columns: Some(vec!["cust".into(), "amt".into()]),
            filter: vec![Pred::In {
                column: "region".into(),
                values: vec![
                    Literal::Text("O'Brien `q`".into()),
                    Literal::Text("x' OR 1=1 --".into()),
                    Literal::Date {
                        year: 2026,
                        month: 2,
                        day: 28,
                    },
                ],
            }],
            group: Some(Grouping {
                keys: vec!["region".into()],
                aggregates: vec![Aggregate {
                    name: "s".into(),
                    function: AggFn::Sum("amt".into()),
                }],
            }),
            joins: vec![Join {
                table: vec!["main".into(), "sales".into(), "customers".into()],
                filter: vec![Pred::NotNull("cid".into())],
                keys: vec![JoinKey {
                    left: "cust".into(),
                    right: "cid".into(),
                    alias: "bicraft_join0_key0".into(),
                }],
                columns: vec![("re`gion".into(), "region".into())],
            }],
            ..Default::default()
        };
        let st = sel(&q);
        assert_eq!(
            st.sql,
            "SELECT `region`, SUM(`amt`) AS `s` FROM `main`.`sales`.`orders` LEFT JOIN \
             (SELECT `cid` AS `bicraft_join0_key0`, `re``gion` AS `region` FROM `main`.`sales`.`customers` \
             WHERE `cid` IS NOT NULL) AS `bicraft_join0` ON `cust` = `bicraft_join0_key0` \
             WHERE `region` IN (:p0, :p1, :p2) GROUP BY `region`"
        );
        let values: Vec<&str> = st
            .parameters
            .iter()
            .filter_map(|p| p.get("value").and_then(Value::as_str))
            .collect();
        assert_eq!(values, ["O'Brien `q`", "x' OR 1=1 --", "2026-02-28"]);
    }
}
