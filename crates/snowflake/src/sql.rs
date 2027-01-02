//! Snowflake SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation.
//!
//! Identifiers are quoted with double quotes (a double quote doubled inside), so names keep
//! their case. Text and number literals are bind variables (`?`, sent in the request's
//! `bindings` with their type, `TEXT` or `FIXED`), never spliced into the text; a date is a text
//! binding read by `TO_DATE(?, 'YYYY-MM-DD')`; a logical is `TRUE` or `FALSE`.

use bicraft_data::connect::{
    AggFn, Arg, CmpOp, Grouping, Literal, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
    TypedColumns,
};
#[cfg(test)]
use bicraft_data::connect::{Join, Pred};
use bicraft_data::sql_text::{self, Dialect};
use serde_json::{Map, Value, json};

/// A statement and its bind variables (`(type, value)`, numbered from 1 in order).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub sql: String,
    pub bindings: Vec<(String, String)>,
    /// The database and schema a native query runs in (the request's `database` and
    /// `schema`); `None` for statements that name their tables in full.
    pub database: Option<String>,
    pub schema: Option<String>,
}

impl Statement {
    pub(crate) fn plain(sql: impl Into<String>) -> Self {
        Self {
            sql: sql.into(),
            bindings: Vec::new(),
            database: None,
            schema: None,
        }
    }

    /// `Value.NativeQuery`'s statement: the query as written, in the database (and schema) of
    /// `path`, its parameters a list bound in order to its `?` markers (a number whole up to
    /// 2^53 as `FIXED`, another as `REAL`, a text as `TEXT`, a logical as `BOOLEAN`).
    pub fn native(query: &str, path: &[String], parameters: &Arg) -> Result<Self, String> {
        let (database, schema) = match path {
            [d] => (d.clone(), None),
            [d, s] => (d.clone(), Some(s.clone())),
            _ => return Err("Value.NativeQuery: give a Snowflake database or schema".into()),
        };
        let mut st = Self::plain(query);
        st.database = Some(database);
        st.schema = schema;
        let items: &[Arg] = match parameters {
            Arg::Null => &[],
            Arg::List(l) => l,
            Arg::Record(f) if f.is_empty() => &[],
            _ => {
                return Err(
                    "Value.NativeQuery: Snowflake parameters are positional (`?`): give them as a list"
                        .into(),
                );
            }
        };
        for (i, a) in items.iter().enumerate() {
            let (ty, v) = match a {
                Arg::Number(x) if x.is_finite() && x.fract() == 0.0 && x.abs() <= 9_007_199_254_740_992.0 => {
                    ("FIXED", format!("{x:.0}"))
                }
                Arg::Number(x) if x.is_finite() => ("REAL", format!("{x:?}")),
                Arg::Text(t) => ("TEXT", t.clone()),
                Arg::Logical(b) => ("BOOLEAN", b.to_string()),
                _ => {
                    return Err(format!(
                        "Value.NativeQuery: Snowflake parameter {} must be a finite number, a text or a logical",
                        i + 1
                    ));
                }
            };
            st.bind(ty, v);
        }
        Ok(st)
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

fn literal(st: &mut Statement, v: &Literal) -> Result<String, String> {
    Ok(match v {
        Literal::Logical(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) | Literal::Fraction { .. } => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
        Literal::Int(n) => st.bind("FIXED", n.to_string()).to_string(),
        Literal::Text(t) => st.bind("TEXT", t.clone()).to_string(),
        Literal::Date { year, month, day } => {
            let p = st.bind("TEXT", format!("{year:04}-{month:02}-{day:02}"));
            format!("TO_DATE({p}, 'YYYY-MM-DD')")
        }
    })
}

/// The dialect of [`sql_text`], whose constants are bound in the statement.
struct Snowflake {
    st: Statement,
    /// The columns in scope that hold doubles.
    doubles: Vec<String>,
}

impl Dialect for Snowflake {
    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        literal(&mut self.st, v)
    }

    fn scope(&mut self, columns: &[RemoteColumn]) {
        self.doubles = sql_text::doubles(columns);
    }

    /// `NaN` is over every number there and equal to itself (Snowflake, "Numeric data types", *Special values*), and
    /// over none for M.
    fn ordered(&self, column: &str, op: CmpOp, comparison: String) -> String {
        if self.doubles.iter().any(|c| c == column) {
            sql_text::over_numbers(op, comparison, || format!("{} <> 'NaN'::FLOAT", ident(column)))
        } else {
            comparison
        }
    }

    /// Snowflake's `COLLATE` function, whose collation outranks the column's (Snowflake,
    /// "Collation support", *Collation precedence*).
    fn collate(&self, operand: &str, collation: &str) -> String {
        format!("COLLATE({operand}, '{collation}')")
    }
}

/// `SELECT … FROM "database"."schema"."table" [WHERE …] [LIMIT n]`; `columns` are those of its tables
/// ([`RemoteQuery::typed`]): a key under a [`RemoteColumn::binary_collation`] is grouped and selected as
/// `COLLATE(key, 'utf8')`.
pub fn select(q: &RemoteQuery, columns: &TypedColumns) -> Result<Statement, String> {
    let mut d = Snowflake {
        st: Statement::plain(""),
        doubles: Vec::new(),
    };
    d.st.sql = sql_text::select_bound(&mut d, q, columns, |d, g| group_list(d, g, &columns.rows))?;
    Ok(d.st)
}

/// The select list of a grouping: the keys, then each aggregate under its name. A row
/// expression ([`AggFn::Row`]) over `columns` computes in Snowflake's exact `NUMBER` (whole
/// numbers and decimals, no overflow below 38 digits), or in `DOUBLE` when a double is among its
/// parts: then every column and constant is cast to `DOUBLE` (a constant such as `2.5` is a
/// `NUMBER(2, 1)` in Snowflake).
fn group_list(d: &mut Snowflake, g: &Grouping, columns: &[RemoteColumn]) -> Result<String, String> {
    // a row expression's texts are bound, the select list being the first text bound
    let d = std::cell::RefCell::new(d);
    let text = |t: &str| d.borrow_mut().literal(&Literal::Text(t.to_string()));
    let date = |v: &Literal| d.borrow_mut().literal(v);
    let mut items: Vec<String> = g
        .keys
        .iter()
        .map(|k| match columns.iter().find(|c| c.name == *k) {
            Some(c) => sql_text::key_item(&**d.borrow(), c),
            None => ident(k),
        })
        .collect();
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
                let units = |e: &str| format!("CAST(CAST(({e}) * 10000 AS BIGINT) AS DOUBLE)");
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
                    text: &text,
                    text_column: &|c: &RemoteColumn| sql_text::key(&**d.borrow(), c),
                    date: &date,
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
    Ok(if items.is_empty() {
        "COUNT(*)".to_string()
    } else {
        items.join(", ")
    })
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

/// Most rows a `SHOW` command gives (Snowflake's SQL reference, *SHOW OBJECTS*): past them it gives the first ones or
/// fails, and `LIMIT … FROM` asks for the next.
pub(crate) const SHOW_ROWS: usize = 10_000;

/// A page of the `SHOW` command `of`, its names after `last`.
fn show(of: &str, last: Option<&str>) -> Statement {
    let from = last.map_or(String::new(), |n| {
        format!(" FROM '{}'", n.replace('\\', "\\\\").replace('\'', "''"))
    });
    Statement::plain(format!("SHOW {of} LIMIT {SHOW_ROWS}{from}"))
}

pub(crate) fn databases(last: Option<&str>) -> Statement {
    show("DATABASES", last)
}

pub(crate) fn schemas(database: &str, last: Option<&str>) -> Statement {
    show(&format!("SCHEMAS IN DATABASE {}", ident(database)), last)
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

    #[test]
    fn native_statements_bind_a_list_in_their_database() {
        let path = ["DB".to_string(), "PUBLIC".to_string()];
        let params = Arg::List(vec![
            Arg::Number(7.0),
            Arg::Number(0.25),
            Arg::Text("x".into()),
            Arg::Logical(false),
        ]);
        let st = Statement::native("select ? , ?, ?, ?", &path, &params).unwrap();
        assert_eq!(st.database.as_deref(), Some("DB"));
        assert_eq!(st.schema.as_deref(), Some("PUBLIC"));
        assert_eq!(
            st.bindings,
            [
                ("FIXED", "7"),
                ("REAL", "0.25"),
                ("TEXT", "x"),
                ("BOOLEAN", "false")
            ]
            .map(|(t, v)| (t.to_string(), v.to_string()))
        );
        assert!(Statement::native("q", &path[..1], &Arg::Null).is_ok());
        assert!(Statement::native("q", &[], &Arg::Null).is_err());
        let named = Arg::Record(vec![("a".into(), Arg::Null)]);
        assert!(Statement::native("q", &path, &named).is_err());
        assert!(Statement::native("q", &path, &Arg::List(vec![Arg::Null])).is_err());
    }

    /// [`select`] of a query without row expressions.
    pub(super) fn sel(q: &RemoteQuery) -> Statement {
        select(q, &TypedColumns::default()).unwrap()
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

    /// `NaN` is over every number in Snowflake and over none in M.
    #[test]
    fn no_condition_keeps_what_is_no_number() {
        let over = |column: &str, op| Pred::Compare {
            column: column.into(),
            op,
            value: Literal::Int(5),
        };
        let col = |name: &str, ty| RemoteColumn {
            name: name.into(),
            ty,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        };
        let rows = vec![col("X", RemoteType::Double), col("N", RemoteType::Decimal)];
        let columns = TypedColumns {
            table: rows.clone(),
            joined: Vec::new(),
            rows,
        };
        let filter = vec![over("X", CmpOp::Ge), over("X", CmpOp::Lt), over("N", CmpOp::Gt)];
        let sql = select(&q(None, filter, None), &columns).unwrap().sql;
        assert!(
            sql.ends_with("WHERE (\"X\" >= ? AND \"X\" <> 'NaN'::FLOAT) AND \"X\" < ? AND \"N\" > ?"),
            "{sql}"
        );
        // a column of a joined table, in the join's own condition and under the name the rows give it
        let mut joined = q(None, vec![over("W", CmpOp::Gt)], None);
        joined.joins = vec![Join {
            table: vec!["SALES".into(), "PUBLIC".into(), "CUSTOMERS".into()],
            filter: vec![over("WEIGHT", CmpOp::Gt)],
            keys: vec![],
            columns: vec![("WEIGHT".into(), "W".into())],
        }];
        let other = vec![col("WEIGHT", RemoteType::Double)];
        let columns = TypedColumns {
            table: columns.table.clone(),
            rows: [columns.rows.clone(), vec![col("W", RemoteType::Double)]].concat(),
            joined: vec![other],
        };
        let sql = select(&joined, &columns).unwrap().sql;
        for name in ["W", "WEIGHT"] {
            assert!(sql.contains(&format!("\"{name}\" <> 'NaN'::FLOAT")), "{sql}");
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
        assert_eq!(
            schemas("my\"db", None).sql,
            "SHOW SCHEMAS IN DATABASE \"my\"\"db\" LIMIT 10000"
        );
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
                    collation: None,
                    upper: None,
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
