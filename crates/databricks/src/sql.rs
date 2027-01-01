//! Databricks SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation.
//!
//! Identifiers are quoted with backticks (a backtick doubled inside); every literal is a named
//! parameter marker (`:p0`) sent in the request's `parameters`, never spliced into the text, so
//! no value can change the statement.

use bicraft_data::connect::{
    AggFn, Arg, CmpOp, Grouping, Literal, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};
#[cfg(test)]
use bicraft_data::connect::{Join, Pred};
use bicraft_data::sql_text::{self, Dialect};
use serde_json::{Value, json};

/// A statement and its parameters (`{name, value, type}` as the API takes them).
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub sql: String,
    pub parameters: Vec<Value>,
    /// The catalog and schema a native query runs in (the request's `catalog` and `schema`);
    /// `None` for statements that name their tables in full.
    pub catalog: Option<String>,
    pub schema: Option<String>,
    /// The columns in scope that may hold `NaN`.
    may_be_nan: Vec<String>,
}

impl Statement {
    pub(crate) fn plain(sql: impl Into<String>) -> Self {
        Self {
            sql: sql.into(),
            parameters: Vec::new(),
            catalog: None,
            schema: None,
            may_be_nan: Vec::new(),
        }
    }

    /// `Value.NativeQuery`'s statement: the query as written, in the catalog (and schema) of
    /// `path`, its parameters a record whose fields fill its `:name` markers (a number whole up
    /// to 2^53 as `BIGINT`, another as `DOUBLE`, a text as `STRING`, a logical as `BOOLEAN`).
    pub fn native(query: &str, path: &[String], parameters: &Arg) -> Result<Self, String> {
        let (catalog, schema) = match path {
            [c] => (c.clone(), None),
            [c, s] => (c.clone(), Some(s.clone())),
            _ => return Err("Value.NativeQuery: give a Databricks catalog or schema".into()),
        };
        let mut st = Self::plain(query);
        st.catalog = Some(catalog);
        st.schema = schema;
        let fields: &[(String, Arg)] = match parameters {
            Arg::Null => &[],
            Arg::Record(f) => f,
            Arg::List(l) if l.is_empty() => &[],
            _ => {
                return Err(
                    "Value.NativeQuery: Databricks parameters are named (`:name`): give them as a record"
                        .into(),
                );
            }
        };
        for (name, a) in fields {
            let regular = name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !regular {
                return Err(format!(
                    "Value.NativeQuery: the parameter name `{name}` is not a regular name"
                ));
            }
            let (ty, v) = match a {
                Arg::Number(x) if x.is_finite() && x.fract() == 0.0 && x.abs() <= 9_007_199_254_740_992.0 => {
                    ("BIGINT", format!("{x:.0}"))
                }
                Arg::Number(x) if x.is_finite() => ("DOUBLE", format!("{x:?}")),
                Arg::Text(t) => ("STRING", t.clone()),
                Arg::Logical(b) => ("BOOLEAN", b.to_string()),
                _ => {
                    return Err(format!(
                        "Value.NativeQuery: the parameter `{name}` must be a finite number, a text or a logical"
                    ));
                }
            };
            st.parameters.push(json!({"name": name, "value": v, "type": ty}));
        }
        Ok(st)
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

fn literal(st: &mut Statement, v: &Literal) -> Result<String, String> {
    Ok(match v {
        Literal::Logical(b) => st.param(b.to_string(), "BOOLEAN"),
        Literal::Int(n) => st.param(n.to_string(), "BIGINT"),
        Literal::Fraction { digits, float: true } => st.param(digits.clone(), "DOUBLE"),
        Literal::Fraction { .. } => return Err("Databricks: a decimal constant is not written".into()),
        Literal::Text(t) => st.param(t.clone(), "STRING"),
        Literal::Date { year, month, day } => st.param(format!("{year:04}-{month:02}-{day:02}"), "DATE"),
        Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
    })
}

impl Dialect for Statement {
    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    fn scope(&mut self, columns: &[RemoteColumn]) {
        let may = |c: &&RemoteColumn| c.ty == RemoteType::Double;
        self.may_be_nan = columns.iter().filter(may).map(|c| c.name.clone()).collect();
    }

    /// `NaN` is greater than every number there ("Special floating point values"), and than none for M.
    fn ordered(&self, column: &str, op: CmpOp, comparison: String) -> String {
        if matches!(op, CmpOp::Gt | CmpOp::Ge) && self.may_be_nan.iter().any(|c| c == column) {
            format!("({comparison} AND NOT isnan({}))", ident(column))
        } else {
            comparison
        }
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        literal(self, v)
    }

    fn scoped(
        &mut self,
        columns: &[RemoteColumn],
        write: &mut dyn FnMut(&mut dyn Dialect) -> Result<String, String>,
    ) -> Option<Result<String, String>> {
        let before = std::mem::take(&mut self.may_be_nan);
        self.scope(columns);
        let written = write(self);
        self.may_be_nan = before;
        Some(written)
    }

    fn beyond_ascii(&self, operand: &str) -> Option<String> {
        Some(format!("({operand}) RLIKE '[^ -~]'"))
    }
}

/// `SELECT … FROM catalog.schema.table [WHERE …] [LIMIT n]`; `columns` are those a grouping's
/// keys and row expressions may read ([`RemoteQuery::row_columns`]): a key under a
/// [`RemoteColumn::binary_collation`] is grouped and selected as `key COLLATE UTF8_BINARY`.
pub fn select(q: &RemoteQuery, columns: &[RemoteColumn]) -> Result<Statement, String> {
    let mut st = Statement::plain("");
    st.scope(columns);
    st.sql = sql_text::select_bound(&mut st, q, columns, |st, g| group_list(st, g, columns))?;
    Ok(st)
}

/// The select list of a grouping: the keys, then each aggregate under its name. A row
/// expression ([`AggFn::Row`]) over `columns` never computes in Spark's integers, which wrap
/// past their width without ANSI mode: whole columns and constants are cast to
/// `DECIMAL(38,0)` (exact, its sums too), or every column to `DOUBLE` when a double is among its
/// parts; a decimal column stays an exact `DECIMAL`.
fn group_list(st: &mut Statement, g: &Grouping, columns: &[RemoteColumn]) -> Result<String, String> {
    // a row expression's texts are bound, the select list being the first text bound
    let st = std::cell::RefCell::new(st);
    let text = |t: &str| literal(&mut st.borrow_mut(), &Literal::Text(t.to_string()));
    let date = |v: &Literal| literal(&mut st.borrow_mut(), v);
    let mut items: Vec<String> = g
        .keys
        .iter()
        .map(|k| match columns.iter().find(|c| c.name == *k) {
            Some(c) => sql_text::key_item(&**st.borrow(), c),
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
                let value = |c: &str, ty: RemoteType, kind: RowKind| match (kind, ty) {
                    (RowKind::Double, _) => format!("CAST({} AS DOUBLE)", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS DECIMAL(38,0))", ident(c)),
                };
                let real = |x: f64| format!("CAST({x:e} AS DOUBLE)");
                let int = |n: i64| format!("CAST({n} AS DECIMAL(38,0))");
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
                    text_column: &|c: &RemoteColumn| sql_text::key(&**st.borrow(), c),
                    date: &date,
                    date_column: &|c: &RemoteColumn| ident(&c.name),
                    nan: "",
                    wide_int: "",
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

    #[test]
    fn native_statements_name_their_parameters_in_their_catalog() {
        let path = ["main".to_string(), "sales".to_string()];
        let params = Arg::Record(vec![
            ("n".into(), Arg::Number(7.0)),
            ("x".into(), Arg::Number(0.25)),
            ("s".into(), Arg::Text("o".into())),
        ]);
        let st = Statement::native("select :n, :x, :s", &path, &params).unwrap();
        assert_eq!(st.catalog.as_deref(), Some("main"));
        assert_eq!(st.schema.as_deref(), Some("sales"));
        assert_eq!(
            st.parameters,
            vec![
                json!({"name": "n", "value": "7", "type": "BIGINT"}),
                json!({"name": "x", "value": "0.25", "type": "DOUBLE"}),
                json!({"name": "s", "value": "o", "type": "STRING"}),
            ]
        );
        assert!(Statement::native("q", &[], &Arg::Null).is_err());
        assert!(Statement::native("q", &path, &Arg::List(vec![Arg::Number(1.0)])).is_err());
        let odd = Arg::Record(vec![("a-b".into(), Arg::Number(1.0))]);
        assert!(Statement::native("q", &path, &odd).is_err());
    }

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

    /// A text in any case, whatever is beyond ASCII with it, and the rows a condition does not keep.
    #[test]
    fn texts_in_any_case_and_contraries() {
        let p = Pred::Not(Box::new(Pred::AnyCase {
            column: "c".into(),
            values: vec!["O'Neil".into()],
            collation: None,
        }));
        assert_eq!(
            sel(&q(None, vec![p], None)).sql,
            "SELECT * FROM `main`.`comptes`.`v``x` WHERE CASE WHEN (UPPER(RTRIM(`c`)) IN (:p0) OR (`c`) RLIKE '[^ -~]') \
             THEN 0 ELSE 1 END = 1"
        );
    }

    /// The key of a row that a condition keeps of another table, a number that is not whole, a moment.
    #[test]
    fn keys_of_another_table_fractions_and_moments() {
        let at = |column: &str, value| Pred::Compare {
            column: column.into(),
            op: CmpOp::Ge,
            value,
        };
        let fraction = |digits: &str, float| Literal::Fraction {
            digits: digits.into(),
            float,
        };
        let among = Pred::Among {
            column: "k".into(),
            table: "T".into(),
            key: "id".into(),
            columns: Vec::new(),
            filter: vec![Pred::NotNull("id".into()), at("w", fraction("2.5", true))],
        };
        let made = sel(&q(None, vec![among], None));
        assert!(
            made.sql
                .ends_with("WHERE `k` IN (SELECT `id` FROM T WHERE `id` IS NOT NULL AND `w` >= :p0)"),
            "{}",
            made.sql
        );
        assert_eq!(
            made.parameters,
            vec![json!({"name": "p0", "value": "2.5", "type": "DOUBLE"})]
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
                    collation: None,
                    upper: None,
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

    #[test]
    fn a_join_without_a_column_list_selects_each_joined_column_once() {
        for columns in [None, Some(vec![])] {
            let q = RemoteQuery {
                table: vec!["main".into(), "sales".into(), "orders".into()],
                columns,
                joins: vec![Join {
                    table: vec!["main".into(), "sales".into(), "customers".into()],
                    filter: vec![Pred::NotNull("cid".into())],
                    keys: vec![JoinKey {
                        left: "cust".into(),
                        right: "cid".into(),
                        alias: "bicraft_join0_key0".into(),
                        collation: None,
                        upper: None,
                    }],
                    columns: vec![("name".into(), "cname".into())],
                }],
                ..Default::default()
            };
            let sql = sel(&q).sql;
            let list = sql.split(" FROM ").next().unwrap();
            // the table's own columns, then the joined one: no bare `*`, which would also list
            // the join's key and column
            assert!(list.contains("`bicraft_table`.*"), "{sql}");
            assert_eq!(list.matches("`cname`").count(), 1, "{sql}");
            assert!(
                sql.contains("`main`.`sales`.`orders` AS `bicraft_table` LEFT JOIN"),
                "{sql}"
            );
        }
    }

    /// The source's NaN is greater than every number, M's than none.
    #[test]
    fn a_nan_is_not_greater_than_a_number() {
        let asked = |op, ty| {
            let filter = vec![Pred::Compare {
                column: "D".into(),
                op,
                value: Literal::Int(5),
            }];
            let q = RemoteQuery {
                table: vec!["a".into(), "b".into(), "c".into()],
                filter,
                ..RemoteQuery::default()
            };
            let d = RemoteColumn {
                name: "D".into(),
                ty,
                comparable: true,
                padded_text: false,
                binary_collation: None,
            };
            select(&q, &[d]).unwrap().sql
        };
        let sql = asked(CmpOp::Gt, RemoteType::Double);
        assert!(sql.contains("AND NOT isnan(`D`)"), "{sql}");
        assert!(
            !asked(CmpOp::Lt, RemoteType::Double)
                .to_lowercase()
                .contains("nan")
        );
        assert!(
            !asked(CmpOp::Gt, RemoteType::Decimal)
                .to_lowercase()
                .contains("nan")
        );
    }
}
