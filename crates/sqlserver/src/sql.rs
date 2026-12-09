//! T-SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation.
//!
//! Identifiers are bracket-quoted (`]` doubled inside). A folded filter compares with numbers,
//! logical values (`1`/`0`) and dates (`DATEFROMPARTS(y, m, d)`) written from typed values, so
//! no text of the query reaches the statement; the rare text literal is an `N'…'` literal with
//! `'` doubled. Character columns of a code page (`char`, `varchar`, `text`) are read as
//! `CAST(… AS nvarchar(…))`, so their text arrives in Unicode whatever the collation.

use bicraft_data::connect::{
    AggFn, CmpOp, Grouping, ListFn, Literal, Pred, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};

use crate::token::Column;

/// `[name]`.
pub fn ident(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

/// `[a].[b].[c]`.
pub fn path(names: &[&str]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

/// `N'text'`.
pub fn text_literal(t: &str) -> String {
    format!("N'{}'", t.replace('\'', "''"))
}

fn literal(v: &Literal) -> String {
    match v {
        Literal::Logical(b) => if *b { "1" } else { "0" }.to_string(),
        Literal::Int(n) => n.to_string(),
        Literal::Text(t) => text_literal(t),
        Literal::Date { year, month, day } => format!("DATEFROMPARTS({year}, {month}, {day})"),
    }
}

/// A predicate in M semantics as T-SQL: a SQL comparison with `NULL` excludes the row, which
/// matches M except for `<>`, where M keeps nulls.
fn predicate(p: &Pred) -> String {
    match p {
        Pred::IsNull(c) => format!("{} IS NULL", ident(c)),
        Pred::NotNull(c) => format!("{} IS NOT NULL", ident(c)),
        Pred::And(v) => {
            let parts: Vec<String> = v.iter().map(predicate).collect();
            format!("({})", parts.join(" AND "))
        }
        Pred::In { column, values } => {
            let vs: Vec<String> = values.iter().map(literal).collect();
            if vs.is_empty() {
                "1 = 0".to_string()
            } else {
                format!("{} IN ({})", ident(column), vs.join(", "))
            }
        }
        Pred::Compare { column, op, value } => {
            let c = ident(column);
            let v = literal(value);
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

/// The select-list item of a column: code-page text cast to `nvarchar`.
fn item(c: &Column) -> String {
    let id = ident(&c.name);
    if c.ty.is_ansi_text() {
        let n = if c.ty.plp || c.ty.len > 4000 || c.ty.len == 0 {
            "max".to_string()
        } else {
            c.ty.len.to_string()
        };
        format!("CAST({id} AS nvarchar({n})) AS {id}")
    } else {
        id
    }
}

/// `SELECT [TOP (n)] … FROM table [WHERE …] [ORDER BY …]` over `table` (a quoted name) whose
/// columns are `columns`.
pub fn select(q: &RemoteQuery, table: &str, columns: &[Column]) -> Result<String, String> {
    select_joined(q, table, columns, &[])
}

/// [`select`] of a query with joins: `joined` holds each joined table's quoted name and columns,
/// in the order of [`RemoteQuery::joins`].
pub fn select_joined(
    q: &RemoteQuery,
    table: &str,
    columns: &[Column],
    joined: &[(String, Vec<Column>)],
) -> Result<String, String> {
    if joined.len() != q.joins.len() {
        return Err("a joined table is missing".into());
    }
    // the joins' columns under their new names, after the table's
    let mut added: Vec<Column> = Vec::new();
    let mut from = table.to_string();
    for (i, (j, (name, cols))) in q.joins.iter().zip(joined).enumerate() {
        let find = |n: &str| {
            cols.iter()
                .find(|c| c.name == n)
                .ok_or_else(|| format!("The column '{n}' of the table wasn't found."))
        };
        let mut items: Vec<String> = Vec::new();
        for k in &j.keys {
            items.push(format!("{} AS {}", ident(&find(&k.right)?.name), ident(&k.alias)));
        }
        for (c, n) in &j.columns {
            let mut col = find(c)?.clone();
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
            where_clause(&j.filter),
            ident(&format!("bicraft_join{i}")),
            on.join(" AND ")
        ));
    }
    let all: Vec<Column> = columns.iter().chain(&added).cloned().collect();
    let table = from.as_str();
    let columns = all.as_slice();
    let wanted: Vec<&Column> = match &q.columns {
        None => columns.iter().collect(),
        Some(names) if names.is_empty() => columns.iter().collect(),
        Some(names) => names
            .iter()
            .map(|n| {
                columns
                    .iter()
                    .find(|c| c.name == *n)
                    .ok_or_else(|| format!("The column '{n}' of the table wasn't found."))
            })
            .collect::<Result<_, _>>()?,
    };
    if let Some(g) = &q.group {
        return grouped(q, g, table, columns);
    }
    let mut list: Vec<String> = wanted.iter().map(|c| item(c)).collect();
    if !q.joins.is_empty() {
        list.extend(added.iter().map(item));
    }
    let mut sql = String::from("SELECT ");
    if let Some(n) = q.limit {
        sql.push_str(&format!("TOP ({n}) "));
    }
    sql.push_str(&if list.is_empty() {
        "*".to_string()
    } else {
        list.join(", ")
    });
    sql.push_str(" FROM ");
    sql.push_str(table);
    sql.push_str(&where_clause(&q.filter));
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
    Ok(sql)
}

/// ` WHERE a AND b …` (top-level conjunctions flattened), or nothing.
fn where_clause(filter: &[Pred]) -> String {
    if filter.is_empty() {
        return String::new();
    }
    fn flat<'p>(p: &'p Pred, out: &mut Vec<&'p Pred>) {
        match p {
            Pred::And(v) => v.iter().for_each(|p| flat(p, out)),
            other => out.push(other),
        }
    }
    let mut atoms = Vec::new();
    filter.iter().for_each(|p| flat(p, &mut atoms));
    let parts: Vec<String> = atoms.into_iter().map(predicate).collect();
    format!(" WHERE {}", parts.join(" AND "))
}

/// `SELECT keys, aggregates FROM table [WHERE …] GROUP BY keys`: sums of `tinyint`, `smallint`
/// and `int` columns are taken as `bigint` (an `int` sum overflows at 2^31, M's does not),
/// counts with `COUNT_BIG`; without keys, `HAVING COUNT_BIG(*) > 0` (no row for no rows, as M).
/// A row expression never computes in `int` (whose product or sum overflows at 2^31): whole
/// columns and constants are cast to `bigint`, or every column to `float` when a double is among
/// its parts; `decimal` and `money` columns stay exact.
fn grouped(q: &RemoteQuery, g: &Grouping, table: &str, columns: &[Column]) -> Result<String, String> {
    let col = |n: &str| {
        columns
            .iter()
            .find(|c| c.name == n)
            .ok_or_else(|| format!("The column '{n}' of the table wasn't found."))
    };
    let mut items: Vec<String> = Vec::new();
    for k in &g.keys {
        // code-page text arrives as Unicode, as in the rows
        items.push(item(col(k)?));
    }
    for a in &g.aggregates {
        let e = match &a.function {
            AggFn::Sum(c) => {
                let c = col(c)?;
                let narrow = matches!(
                    c.ty.remote(),
                    Ok((RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32, _))
                );
                if narrow {
                    format!("SUM(CAST({} AS bigint))", ident(&c.name))
                } else {
                    format!("SUM({})", ident(&c.name))
                }
            }
            AggFn::Min(c) => format!("MIN({})", ident(&col(c)?.name)),
            AggFn::Max(c) => format!("MAX({})", ident(&col(c)?.name)),
            AggFn::Count(c) => format!("COUNT_BIG({})", ident(&col(c)?.name)),
            AggFn::Rows => "COUNT_BIG(*)".to_string(),
            AggFn::Row(f, e) => {
                let remote: Vec<RemoteColumn> = columns
                    .iter()
                    .filter_map(|c| {
                        let (ty, comparable) = c.ty.remote().ok()?;
                        Some(RemoteColumn {
                            name: c.name.clone(),
                            ty,
                            comparable,
                            padded_text: false,
                        })
                    })
                    .collect();
                let kind = e
                    .kind(&|c| remote.iter().find(|x| x.name == c).map(|x| x.ty))
                    .ok_or("a row expression the source would not compute as the model does")?;
                let value = |c: &str, ty: RemoteType, kind: RowKind| match (kind, ty) {
                    (RowKind::Double, _) => format!("CAST({} AS float)", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS bigint)", ident(c)),
                };
                let real = |x: f64| format!("CAST({x:e} AS float)");
                let int = |n: i64| format!("CAST({n} AS bigint)");
                let w = RowSql {
                    ident: &ident,
                    value: &value,
                    real: &real,
                    double_product: "",
                };
                let f = match f {
                    ListFn::Count => "COUNT_BIG",
                    f => f.sql(),
                };
                format!("{f}({})", e.sql_typed(kind, &remote, &w, &int)?)
            }
        };
        items.push(format!("{e} AS {}", ident(&a.name)));
    }
    if items.is_empty() {
        items.push("COUNT_BIG(*)".to_string());
    }
    let mut sql = format!("SELECT {} FROM {table}", items.join(", "));
    sql.push_str(&where_clause(&q.filter));
    if g.keys.is_empty() {
        sql.push_str(" HAVING COUNT_BIG(*) > 0");
    } else {
        let keys: Vec<String> = g.keys.iter().map(|k| ident(k)).collect();
        sql.push_str(&format!(" GROUP BY {}", keys.join(", ")));
    }
    Ok(sql)
}

/// The columns of a table, without rows.
pub fn columns(table: &str) -> String {
    format!("SELECT TOP (0) * FROM {table}")
}

/// The databases the login may open.
pub fn databases() -> &'static str {
    "SELECT name FROM sys.databases WHERE HAS_DBACCESS(name) = 1 ORDER BY name"
}

/// The user tables and views of a database (`None`: the login's), with their schema.
pub fn objects(database: Option<&str>) -> String {
    let p = database.map(|d| format!("{}.", ident(d))).unwrap_or_default();
    format!(
        "SELECT s.name, o.name, o.type FROM {p}sys.objects AS o JOIN {p}sys.schemas AS s \
         ON s.schema_id = o.schema_id WHERE o.type IN ('U', 'V') AND o.is_ms_shipped = 0 \
         ORDER BY s.name, o.name"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::TypeInfo;
    use crate::wire::Rd;
    use bicraft_data::connect::SortKey;

    const Q: &str = "q]ty";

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
        // int (sums as bigint), bigint, a key
        let cols = vec![col(Q, &[0x38]), col("big", &[0x7F]), col("k", &[0x38])];
        let mut q = RemoteQuery {
            table: vec![],
            columns: Some(vec!["k".into(), Q.into()]),
            filter: vec![Pred::NotNull("k".into())],
            group: Some(grouping(&["k"])),
            ..Default::default()
        };
        assert_eq!(
            select(&q, "[dbo].[T]", &cols).unwrap(),
            "SELECT [k], SUM(CAST([q]]ty] AS bigint)) AS [s], MIN([q]]ty]) AS [lo], MAX([q]]ty]) AS [hi], \
             COUNT_BIG([q]]ty]) AS [n], COUNT_BIG(*) AS [r] FROM [dbo].[T] WHERE [k] IS NOT NULL GROUP BY [k]"
        );
        q.group = Some(Grouping {
            keys: vec![],
            aggregates: vec![bicraft_data::connect::Aggregate {
                name: "s".into(),
                function: AggFn::Sum("big".into()),
            }],
        });
        assert_eq!(
            select(&q, "[dbo].[T]", &cols).unwrap(),
            "SELECT SUM([big]) AS [s] FROM [dbo].[T] WHERE [k] IS NOT NULL HAVING COUNT_BIG(*) > 0"
        );
        q.group = Some(grouping(&["nope"]));
        assert!(select(&q, "[dbo].[T]", &cols).is_err());
    }

    fn col(name: &str, ty: &[u8]) -> Column {
        Column {
            name: name.into(),
            ty: TypeInfo::read(&mut Rd::new(ty)).unwrap(),
        }
    }

    #[test]
    fn select_statements() {
        let cols = vec![
            col("id", &[0x38]),
            col("name]x", &[0xA7, 50, 0, 9, 4, 0xD0, 0, 0x34]),
            col("day", &[0x28]),
            col("note", &[0xA7, 0xFF, 0xFF, 9, 4, 0xD0, 0, 0x34]),
        ];
        let q = RemoteQuery {
            table: vec!["dbo.T".into()],
            columns: None,
            ..Default::default()
        };
        assert_eq!(
            select(&q, "[dbo].[T]", &cols).unwrap(),
            "SELECT [id], CAST([name]]x] AS nvarchar(50)) AS [name]]x], [day], CAST([note] AS nvarchar(max)) AS [note] FROM [dbo].[T]"
        );
        let q = RemoteQuery {
            table: vec![],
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
            group: None,
            joins: Vec::new(),
        };
        assert_eq!(
            select(&q, "[db].[dbo].[T]", &cols).unwrap(),
            "SELECT TOP (10) [day], [id] FROM [db].[dbo].[T] WHERE ([id] <> -3 OR [id] IS NULL) AND [day] IS NOT NULL \
             AND [day] >= DATEFROMPARTS(2026, 1, 2) ORDER BY [day] DESC, [id] ASC"
        );
        let missing = RemoteQuery {
            columns: Some(vec!["nope".into()]),
            ..Default::default()
        };
        assert!(select(&missing, "[t]", &cols).is_err());
        assert_eq!(text_literal("it's"), "N'it''s'");
        assert_eq!(path(&["a]", "b"]), "[a]]].[b]");
        assert!(objects(Some("S]x")).contains("FROM [S]]x].sys.objects AS o JOIN [S]]x].sys.schemas"));
    }
}

#[cfg(test)]
mod join_tests {
    use super::*;
    use crate::types::TypeInfo;
    use crate::wire::Rd;
    use bicraft_data::connect::{Aggregate, Join, JoinKey};

    fn col(name: &str, ty: &[u8]) -> Column {
        Column {
            name: name.into(),
            ty: TypeInfo::read(&mut Rd::new(ty)).unwrap(),
        }
    }

    /// `nvarchar(100)` under `Latin1_General_BIN2` (fBinary2), `Latin1_General_CI_AS`, and a SQL
    /// collation (sort id 52); `varchar(50)` under `Latin1_General_BIN`.
    const NV_BIN2: &[u8] = &[0xE7, 200, 0, 0x09, 0x04, 0x00, 0x02, 0x00];
    const NV_CI: &[u8] = &[0xE7, 200, 0, 0x09, 0x04, 0xD0, 0x00, 0x00];
    const NV_SQL: &[u8] = &[0xE7, 200, 0, 0x09, 0x04, 0x00, 0x02, 0x34];
    const V_BIN: &[u8] = &[0xA7, 50, 0, 0x09, 0x04, 0x00, 0x01, 0x00];

    #[test]
    fn binary_collations_compare_text_up_to_trailing_spaces() {
        assert!(col("a", NV_BIN2).ty.padded_text());
        assert!(col("a", V_BIN).ty.padded_text());
        assert!(!col("a", NV_CI).ty.padded_text());
        assert!(!col("a", NV_SQL).ty.padded_text());
        assert!(!col("a", &[0x38]).ty.padded_text());
    }

    #[test]
    fn in_lists_and_joins() {
        let orders = vec![col("id", &[0x38]), col("cust", &[0x38]), col("amt", &[0x38])];
        let customers = vec![col("cid", &[0x38]), col("name", NV_BIN2), col("co]de", V_BIN)];
        let q = RemoteQuery {
            table: vec![],
            columns: Some(vec!["cust".into(), "amt".into()]),
            filter: vec![Pred::In {
                column: "cname".into(),
                values: vec![
                    Literal::Text("O'Brien".into()),
                    Literal::Text("x'); DROP TABLE t; --".into()),
                    Literal::Text("é😀\u{0}".into()),
                ],
            }],
            group: Some(Grouping {
                keys: vec!["cname".into(), "code".into()],
                aggregates: vec![Aggregate {
                    name: "s".into(),
                    function: AggFn::Sum("amt".into()),
                }],
            }),
            joins: vec![Join {
                table: vec!["dbo".into(), "C".into()],
                filter: vec![Pred::NotNull("cid".into())],
                keys: vec![JoinKey {
                    left: "cust".into(),
                    right: "cid".into(),
                    alias: "bicraft_join0_key0".into(),
                }],
                columns: vec![("name".into(), "cname".into()), ("co]de".into(), "code".into())],
            }],
            ..Default::default()
        };
        let joined = [("[dbo].[C]".to_string(), customers)];
        assert_eq!(
            select_joined(&q, "[dbo].[O]", &orders, &joined).unwrap(),
            "SELECT [cname], CAST([code] AS nvarchar(50)) AS [code], SUM(CAST([amt] AS bigint)) AS [s] \
             FROM [dbo].[O] LEFT JOIN (SELECT [cid] AS [bicraft_join0_key0], [name] AS [cname], [co]]de] AS [code] \
             FROM [dbo].[C] WHERE [cid] IS NOT NULL) AS [bicraft_join0] ON [cust] = [bicraft_join0_key0] \
             WHERE [cname] IN (N'O''Brien', N'x''); DROP TABLE t; --', N'é😀\u{0}') GROUP BY [cname], [code]"
        );
        // the rows themselves: the table's columns, then the join's
        let rows = RemoteQuery {
            group: None,
            ..q.clone()
        };
        assert!(
            select_joined(&rows, "[dbo].[O]", &orders, &joined)
                .unwrap()
                .starts_with("SELECT [cust], [amt], [cname], CAST([code] AS nvarchar(50)) AS [code] FROM [dbo].[O] LEFT JOIN ")
        );
        // a join without its table's columns
        assert!(select_joined(&q, "[dbo].[O]", &orders, &[]).is_err());
    }
}
