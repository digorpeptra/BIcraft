//! T-SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation.
//!
//! Identifiers are bracket-quoted (`]` doubled inside). A folded filter compares with numbers,
//! logical values (`1`/`0`) and dates (`DATEFROMPARTS(y, m, d)`) written from typed values, so
//! no text of the query reaches the statement; the rare text literal is an `N'…'` literal with
//! `'` doubled. Character columns of a code page (`char`, `varchar`, `text`) are read as
//! `CAST(… AS nvarchar(…))`, so their text arrives in Unicode whatever the collation.

use bicraft_data::connect::{
    AggFn, Arg, Grouping, ListFn, Literal, RemoteColumn, RemoteQuery, RemoteType, RowKind, RowSql,
};

#[cfg(test)]
use bicraft_data::connect::{CmpOp, Pred};
use bicraft_data::sql_text::{self, Dialect};

use crate::token::Column;

/// `[name]`.
pub fn ident(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

/// `[a].[b].[c]`.
pub fn path(names: &[&str]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

/// A native query as a derived table, so the steps that fold after it read from it: on lines of
/// its own, so a comment ending the query does not swallow the closing parenthesis.
pub fn derived(query: &str) -> String {
    format!("(\n{query}\n) AS {}", ident("_"))
}

/// The `DECLARE` of each named parameter of a native query (`Value.NativeQuery(…, [id = 5])`
/// reads `@id`), in order, one per line: a regular name, and a null, logical, number, text,
/// binary, date, time or date and time value, written as a literal of the value's own kind. Sent before the query in the
/// same batch.
pub fn declares(params: &[(String, Arg)]) -> Result<String, String> {
    let mut out = String::new();
    let mut seen: Vec<String> = Vec::new();
    for (name, value) in params {
        let regular = name.len() <= 127
            && name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !regular {
            return Err(format!(
                "Value.NativeQuery: the parameter name `{name}` is not a regular SQL Server name"
            ));
        }
        let folded = name.to_ascii_lowercase();
        if seen.contains(&folded) {
            return Err(format!(
                "Value.NativeQuery: the parameter `{name}` is given twice"
            ));
        }
        seen.push(folded);
        let (ty, lit) = match value {
            Arg::Null => ("sql_variant", "NULL".to_string()),
            Arg::Logical(b) => ("bit", if *b { "1" } else { "0" }.to_string()),
            Arg::Number(x) if !x.is_finite() => {
                return Err(format!(
                    "Value.NativeQuery: the parameter `{name}` is not a finite number"
                ));
            }
            Arg::Number(x) if x.fract() == 0.0 && x.abs() <= 9_007_199_254_740_992.0 => {
                ("bigint", format!("{x:.0}"))
            }
            Arg::Number(x) => ("float", format!("{x:e}")),
            Arg::Text(t) => ("nvarchar(max)", text_literal(t)),
            Arg::Binary(b) => {
                let mut hex = String::with_capacity(2 + b.len().saturating_mul(2));
                hex.push_str("0x");
                for byte in b {
                    hex.push_str(&format!("{byte:02X}"));
                }
                ("varbinary(max)", hex)
            }
            Arg::Date { year, month, day } => ("date", format!("'{year:04}-{month:02}-{day:02}'")),
            Arg::Time(ms) => ("time(3)", format!("'{}'", clock(*ms))),
            // the ISO 8601 form with `T`, read the same whatever the session's language
            Arg::DateTime {
                year,
                month,
                day,
                millis,
                offset_minutes,
            } => {
                let at = format!("{year:04}-{month:02}-{day:02}T{}", clock(*millis));
                match offset_minutes {
                    None => ("datetime2(3)", format!("'{at}'")),
                    Some(o) => {
                        let sign = if *o < 0 { '-' } else { '+' };
                        let m = o.unsigned_abs();
                        (
                            "datetimeoffset(3)",
                            format!("'{at}{sign}{:02}:{:02}'", m / 60, m % 60),
                        )
                    }
                }
            }
            _ => {
                return Err(format!(
                    "Value.NativeQuery: the parameter `{name}` must be null, a logical, a number, a text, a binary, a date, a time or a date and time value"
                ));
            }
        };
        out.push_str(&format!("DECLARE @{name} {ty} = {lit};\n"));
    }
    Ok(out)
}

/// Milliseconds since midnight as `hh:mm:ss.fff`.
fn clock(ms: u32) -> String {
    let s = ms / 1000;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        s / 3600,
        s / 60 % 60,
        s % 60,
        ms % 1000
    )
}

/// `N'text'`.
pub fn text_literal(t: &str) -> String {
    format!("N'{}'", t.replace('\'', "''"))
}

fn literal(v: &Literal) -> Result<String, String> {
    Ok(match v {
        Literal::Logical(b) => if *b { "1" } else { "0" }.to_string(),
        Literal::Int(n) => n.to_string(),
        Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
        Literal::Text(t) => text_literal(t),
        Literal::Date { year, month, day } => format!("DATEFROMPARTS({year}, {month}, {day})"),
    })
}

/// The dialect of [`sql_text`].
struct Tsql;

impl Dialect for Tsql {
    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        literal(v)
    }

    /// `operand COLLATE collation`; code-page text compared as Unicode
    /// ([`crate::types::UNICODE_BIN2`]) as `CAST(operand AS nvarchar(max)) COLLATE
    /// Latin1_General_100_BIN2`.
    fn collate(&self, operand: &str, collation: &str) -> String {
        if collation == crate::types::UNICODE_BIN2 {
            format!("CAST({operand} AS nvarchar(max)) COLLATE Latin1_General_100_BIN2")
        } else {
            format!("{operand} COLLATE {collation}")
        }
    }

    /// (`operand` is under a `BIN2` collation, whose ranges are of code units)
    fn beyond_ascii(&self, operand: &str) -> Option<String> {
        Some(format!("({operand}) LIKE N'%[^ -~]%'"))
    }

    fn never(&self) -> &'static str {
        "1 = 0"
    }
}

/// The select-list item of a column: code-page text cast to `nvarchar`.
fn item(c: &Column) -> String {
    item_of(c, &ident(&c.name))
}

/// The select-list item of a column read as `value` (its identifier, or the column under a
/// collation): code-page text cast to `nvarchar`, named after the column.
fn item_of(c: &Column, value: &str) -> String {
    let id = ident(&c.name);
    if c.ty.is_ansi_text() {
        let n = if c.ty.plp || c.ty.len > 4000 || c.ty.len == 0 {
            "max".to_string()
        } else {
            c.ty.len.to_string()
        };
        format!("CAST({value} AS nvarchar({n})) AS {id}")
    } else if value != id {
        format!("{value} AS {id}")
    } else {
        id
    }
}

/// The `FROM` text of a [`RemoteQuery::union`]: `(SELECT … FROM t1 … UNION ALL SELECT … FROM t2
/// …) AS [bicraft_union]`, `names` holding each branch's quoted table name.
pub fn union(q: &RemoteQuery, names: &[String]) -> Result<String, String> {
    sql_text::union_all(&mut Tsql, &q.union, names, true)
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
        for k in &j.keys {
            find(&k.right)?;
        }
        for (c, n) in &j.columns {
            let mut col = find(c)?.clone();
            col.name.clone_from(n);
            added.push(col);
        }
        from.push_str(&sql_text::left_join(&mut Tsql, i, j, name, true)?);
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
    // a column list names the table's columns only; without one, `wanted` already holds the
    // joins' columns after the table's
    if q.columns.as_ref().is_some_and(|c| !c.is_empty()) && !q.joins.is_empty() {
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
    sql.push_str(&sql_text::where_clause(&mut Tsql, &q.filter, true)?);
    sql.push_str(&sql_text::order_by(&Tsql, &q.sort, "ASC", "DESC"));
    Ok(sql)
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
    let remote: Vec<RemoteColumn> = columns
        .iter()
        .filter_map(|c| {
            let (ty, comparable) = c.ty.remote().ok()?;
            Some(RemoteColumn {
                name: c.name.clone(),
                ty,
                comparable,
                padded_text: false,
                binary_collation: c.ty.binary_twin(),
            })
        })
        .collect();
    let mut items: Vec<String> = Vec::new();
    for k in &g.keys {
        // code-page text arrives as Unicode, as in the rows; under its binary twin when grouped
        // under one ([`RemoteColumn::binary_collation`])
        let c = col(k)?;
        let value = match remote.iter().find(|r| r.name == *k) {
            Some(r) => sql_text::key(&Tsql, r),
            None => ident(k),
        };
        items.push(item_of(c, &value));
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
                } else if q.wide_sums && matches!(c.ty.remote(), Ok((RemoteType::Int64, _))) {
                    // a sum of `bigint` past one is an error
                    format!("SUM(CAST({} AS decimal(38, 0)))", ident(&c.name))
                } else {
                    format!("SUM({})", ident(&c.name))
                }
            }
            AggFn::Min(c) => format!("MIN({})", ident(&col(c)?.name)),
            AggFn::Max(c) => format!("MAX({})", ident(&col(c)?.name)),
            AggFn::Count(c) => format!("COUNT_BIG({})", ident(&col(c)?.name)),
            AggFn::Rows => "COUNT_BIG(*)".to_string(),
            AggFn::Row(f, e) => {
                let kind = e
                    .kind(&|c| remote.iter().find(|x| x.name == c).map(|x| x.ty))
                    .ok_or("a row expression the source would not compute as the model does")?;
                // M computes whole numbers as doubles, which overflow nothing
                let kind = if q.wide_sums && kind == RowKind::Whole {
                    RowKind::Double
                } else {
                    kind
                };
                let value = |c: &str, ty: RemoteType, kind: RowKind| match (kind, ty) {
                    (RowKind::Double, _) => format!("CAST({} AS float)", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS bigint)", ident(c)),
                };
                let real = |x: f64| format!("CAST({x:e} AS float)");
                let int = |n: i64| format!("CAST({n} AS bigint)");
                // a `money` times 10 000 is a `money`, which overflows past 922 337 203 685 477
                let units =
                    |e: &str| format!("CAST(CAST(CAST(({e}) AS decimal(38,4)) * 10000 AS bigint) AS float)");
                let whole = |e: &str| format!("CAST({e} AS bigint)");
                let text = |t: &str| Ok(text_literal(t));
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
                    text_column: &|c: &RemoteColumn| sql_text::key(&Tsql, c),
                    nan: "",
                    wide_int: "",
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
    sql_text::grouped(&mut Tsql, q, &g.keys, &remote, table, items, "COUNT_BIG(*)")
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

/// The foreign keys of a database (`None`: the login's), a row per key column in key order: its
/// name, the holding table's schema and name, the column, the referenced table's schema and name
/// and the referenced column.
pub fn foreign_keys(database: Option<&str>) -> String {
    let p = database.map(|d| format!("{}.", ident(d))).unwrap_or_default();
    format!(
        "SELECT f.name, ps.name, po.name, pc.name, rs.name, ro.name, rc.name \
         FROM {p}sys.foreign_keys AS f \
         JOIN {p}sys.foreign_key_columns AS k ON k.constraint_object_id = f.object_id \
         JOIN {p}sys.objects AS po ON po.object_id = k.parent_object_id \
         JOIN {p}sys.schemas AS ps ON ps.schema_id = po.schema_id \
         JOIN {p}sys.columns AS pc ON pc.object_id = k.parent_object_id AND pc.column_id = k.parent_column_id \
         JOIN {p}sys.objects AS ro ON ro.object_id = k.referenced_object_id \
         JOIN {p}sys.schemas AS rs ON rs.schema_id = ro.schema_id \
         JOIN {p}sys.columns AS rc ON rc.object_id = k.referenced_object_id AND rc.column_id = k.referenced_column_id \
         ORDER BY ps.name, po.name, f.name, k.constraint_column_id"
    )
}

/// The words Dataverse's SQL refuses, with why (Microsoft Learn, "How Dataverse SQL differs from
/// Transact-SQL": no DML, DDL, DCL, TCL, procedures or control of flow, no `INTO`, `OPTION`,
/// `WITH` (common table expressions, hints), `OVER`, `ROLLUP`, `CUBE`, grouping sets, full-text
/// `FREETEXT`).
const DATAVERSE_REFUSED: &[(&str, &str)] = &[
    ("INSERT", "the TDS endpoint is read-only"),
    ("UPDATE", "the TDS endpoint is read-only"),
    ("DELETE", "the TDS endpoint is read-only"),
    ("MERGE", "the TDS endpoint is read-only"),
    ("TRUNCATE", "the TDS endpoint is read-only"),
    ("BULK", "the TDS endpoint is read-only"),
    (
        "INTO",
        "SELECT … INTO writes a table and the TDS endpoint is read-only",
    ),
    ("CREATE", "it takes no data definition statement"),
    ("ALTER", "it takes no data definition statement"),
    ("DROP", "it takes no data definition statement"),
    ("GRANT", "it takes no permission statement"),
    ("REVOKE", "it takes no permission statement"),
    ("DENY", "it takes no permission statement"),
    ("EXEC", "it runs no stored procedure"),
    ("EXECUTE", "it runs no stored procedure"),
    ("BEGIN", "it takes no transaction or block"),
    ("COMMIT", "it takes no transaction"),
    ("ROLLBACK", "it takes no transaction"),
    ("SAVE", "it takes no transaction"),
    ("TRAN", "it takes no transaction"),
    ("TRANSACTION", "it takes no transaction"),
    ("USE", "it takes no USE"),
    ("PRINT", "it takes no PRINT"),
    ("IF", "it takes no IF … ELSE"),
    ("WHILE", "it takes no WHILE"),
    ("GOTO", "it takes no GOTO"),
    ("WAITFOR", "it takes no WAITFOR"),
    ("RAISERROR", "it takes no RAISERROR"),
    ("THROW", "it takes no THROW"),
    ("OPENROWSET", "it reads no other data source"),
    ("OPENQUERY", "it reads no other data source"),
    ("OPENDATASOURCE", "it reads no other data source"),
    ("WITH", "it takes no common table expression or hint (WITH)"),
    ("OPTION", "it takes no query hint (OPTION)"),
    ("OVER", "it takes no window function (OVER)"),
    ("ROLLUP", "it takes no ROLLUP"),
    ("CUBE", "it takes no CUBE"),
    ("GROUPING", "it takes no grouping sets"),
    ("FREETEXT", "it takes no FREETEXT"),
    ("FREETEXTTABLE", "it takes no FREETEXT"),
    ("DBCC", "it takes no DBCC"),
    ("BACKUP", "it takes no BACKUP"),
    ("RESTORE", "it takes no RESTORE"),
    ("KILL", "it takes no KILL"),
    ("SHUTDOWN", "it takes no SHUTDOWN"),
    ("RECONFIGURE", "it takes no RECONFIGURE"),
    ("CHECKPOINT", "it takes no CHECKPOINT"),
];

/// The keywords of a T-SQL text in order, upper case: its words outside string literals,
/// quoted identifiers (`[…]`, `"…"`) and comments (`--`, nested `/* */`); variables (`@x`) and
/// temporary names (`#t`) left out.
fn keywords(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' | '[' => {
                let close = if c == '[' { ']' } else { c };
                while let Some(d) = chars.next() {
                    // a doubled closing character stands for itself
                    if d == close && chars.next_if_eq(&close).is_none() {
                        break;
                    }
                }
            }
            '-' if chars.next_if_eq(&'-').is_some() => {
                for d in chars.by_ref() {
                    if d == '\n' {
                        break;
                    }
                }
            }
            '/' if chars.next_if_eq(&'*').is_some() => {
                let mut depth = 1usize;
                while depth > 0 {
                    match chars.next() {
                        None => break,
                        Some('/') if chars.next_if_eq(&'*').is_some() => depth = depth.saturating_add(1),
                        Some('*') if chars.next_if_eq(&'/').is_some() => depth = depth.saturating_sub(1),
                        Some(_) => {}
                    }
                }
            }
            c if c.is_alphabetic() || c == '_' || c == '@' || c == '#' => {
                let mut word = String::from(c);
                while let Some(d) =
                    chars.next_if(|d| d.is_alphanumeric() || matches!(d, '_' | '@' | '#' | '$'))
                {
                    word.push(d);
                }
                if !word.starts_with(['@', '#']) {
                    out.push(word.to_uppercase());
                }
            }
            _ => {}
        }
    }
    out
}

/// Why Dataverse's TDS endpoint would refuse a native query, `None` when it is a read in the
/// subset Dataverse's SQL takes (Microsoft Learn: `SELECT`, with `DECLARE`d variables): a
/// statement that writes or changes anything, and the documented exclusions
/// ([`DATAVERSE_REFUSED`], `AT TIME ZONE`), are refused before anything is sent.
pub fn dataverse_refusal(query: &str) -> Option<String> {
    let words = keywords(query);
    match words.first().map(String::as_str) {
        None => return Some("the query has no statement".into()),
        Some("SELECT" | "DECLARE") => {}
        Some(w) => {
            return Some(format!(
                "Dataverse's SQL runs SELECT statements only (the TDS endpoint is read-only), not {w}"
            ));
        }
    }
    if let Some((w, why)) = words
        .iter()
        .find_map(|w| DATAVERSE_REFUSED.iter().find(|(r, _)| *r == w.as_str()))
    {
        return Some(format!("Dataverse's SQL refuses {w}: {why}"));
    }
    if words.windows(2).any(|p| p == ["TIME", "ZONE"]) {
        return Some("Dataverse's SQL refuses AT TIME ZONE".into());
    }
    None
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

    /// M adds whole numbers as doubles: a sum past 64 bits is no error.
    #[test]
    fn wide_sums_are_decimals() {
        let cols = vec![col(Q, &[0x7F]), col("k", &[0x38])];
        let q = RemoteQuery {
            group: Some(grouping(&["k"])),
            wide_sums: true,
            ..Default::default()
        };
        let sql = select(&q, "[dbo].[T]", &cols).unwrap();
        assert!(
            sql.contains("SUM(CAST([q]]ty] AS decimal(38, 0))) AS [s]"),
            "{sql}"
        );
        let sql = select(&q, "[dbo].[T]", &[col(Q, &[0x38]), col("k", &[0x38])]).unwrap();
        assert!(sql.contains("SUM(CAST([q]]ty] AS bigint)) AS [s]"), "{sql}");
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
            union: Vec::new(),
            having: vec![],
            join_limits: vec![],
            wide_sums: false,
            ..Default::default()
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

    #[test]
    fn dataverse_takes_reads_only() {
        // reads, with refused words only inside literals, quoted names and comments
        for q in [
            "SELECT TOP 10 name FROM account",
            "  select [update], \"delete\" FROM account WHERE name <> 'drop table x'' --'",
            "-- insert\nSELECT 1 /* exec /* nested */ update */",
            "DECLARE @n int = 5; SELECT TOP (@n) CASE WHEN x = 1 THEN 'a' ELSE 'b' END FROM #t",
            "SELECT a.name, c.fullname FROM account a JOIN contact c ON c.parentcustomerid = a.accountid UNION SELECT 'x', 'y'",
        ] {
            assert_eq!(dataverse_refusal(q), None, "{q}");
        }
        // writes, definitions, procedures and the documented exclusions
        for (q, word) in [
            ("INSERT INTO account (name) VALUES ('x')", "INSERT"),
            ("SELECT 1; DELETE FROM account", "DELETE"),
            ("SELECT name INTO #copy FROM account", "INTO"),
            ("WITH c AS (SELECT 1 AS n) SELECT n FROM c", "WITH"),
            ("SELECT * FROM account WITH (NOLOCK)", "WITH"),
            ("EXEC sp_who", "EXEC"),
            ("select row_number() over (order by name) from account", "OVER"),
            ("SELECT createdon AT TIME ZONE 'UTC' FROM account", "TIME ZONE"),
            ("SELECT 1 OPTION (MAXDOP 1)", "OPTION"),
            ("", "no statement"),
            ("/* only */ -- comments", "no statement"),
        ] {
            let why = dataverse_refusal(q).unwrap_or_default();
            assert!(why.contains(word), "{q}: {why}");
        }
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

    /// Character data under a collation that is not binary groups under its binary twin, in the
    /// code page it is stored in; other code pages, binary collations and numbers have none.
    #[test]
    fn non_binary_collations_group_under_their_binary_twin() {
        // `varchar(50)` under Japanese_CI_AS (code page 932) and under a UTF-8 collation
        const V_JA: &[u8] = &[0xA7, 50, 0, 0x11, 0x04, 0xD0, 0x00, 0x00];
        const V_UTF8: &[u8] = &[0xA7, 50, 0, 0x09, 0x04, 0xD0, 0x04, 0x00];
        const V_SQL: &[u8] = &[0xA7, 50, 0, 0x09, 0x04, 0xD0, 0x00, 0x34];
        let twin = |ty: &[u8]| col("a", ty).ty.binary_twin();
        assert_eq!(twin(NV_CI), Some("Latin1_General_100_BIN2"));
        assert_eq!(twin(NV_SQL), Some("Latin1_General_100_BIN2"));
        assert_eq!(twin(V_SQL), Some("Latin1_General_100_BIN2"));
        assert_eq!(twin(V_UTF8), Some("Latin1_General_100_BIN2_UTF8"));
        assert_eq!(twin(V_JA), Some(crate::types::UNICODE_BIN2));
        for none in [NV_BIN2, V_BIN, &[0x38][..]] {
            assert_eq!(twin(none), None, "{none:?}");
        }
        let cols = vec![col("n", NV_CI), col("v", V_SQL), col("q", &[0x38])];
        let q = RemoteQuery {
            table: vec![],
            group: Some(Grouping {
                keys: vec!["n".into(), "v".into()],
                aggregates: vec![bicraft_data::connect::Aggregate {
                    name: "s".into(),
                    function: AggFn::Sum("q".into()),
                }],
            }),
            ..Default::default()
        };
        let sql = select(&q, "[t]", &cols).unwrap();
        for want in [
            "SELECT [n] COLLATE Latin1_General_100_BIN2 AS [n], \
             CAST([v] COLLATE Latin1_General_100_BIN2 AS nvarchar(50)) AS [v], ",
            " GROUP BY [n] COLLATE Latin1_General_100_BIN2, [v] COLLATE Latin1_General_100_BIN2",
        ] {
            assert!(sql.contains(want), "{want}\n{sql}");
        }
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
                    collation: None,
                    upper: None,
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

    #[test]
    fn a_join_without_a_column_list_selects_each_joined_column_once() {
        let orders = vec![col("id", &[0x38]), col("cust", &[0x38])];
        let customers = vec![col("cid", &[0x38]), col("name", NV_BIN2), col("code", V_BIN)];
        let joined = [("[dbo].[C]".to_string(), customers)];
        for columns in [None, Some(vec![])] {
            let q = RemoteQuery {
                columns,
                joins: vec![Join {
                    table: vec!["dbo".into(), "C".into()],
                    filter: vec![Pred::NotNull("cid".into())],
                    keys: vec![JoinKey {
                        left: "cust".into(),
                        right: "cid".into(),
                        alias: "bicraft_join0_key0".into(),
                        collation: None,
                        upper: None,
                    }],
                    columns: vec![("name".into(), "cname".into()), ("code".into(), "ccode".into())],
                }],
                ..Default::default()
            };
            let sql = select_joined(&q, "[dbo].[O]", &orders, &joined).unwrap();
            let list = sql.split(" FROM [dbo].[O]").next().unwrap();
            // the table's columns and each joined one, once
            for name in ["[id]", "[cust]", "[cname]", "AS [ccode]"] {
                assert_eq!(list.matches(name).count(), 1, "{name} in {sql}");
            }
        }
    }

    /// A text in any case, whatever is beyond ASCII with it, and the rows a condition does not keep.
    #[test]
    fn texts_in_any_case_and_contraries() {
        let bin = "Latin1_General_100_BIN2";
        let p = Pred::Not(Box::new(Pred::AnyCase {
            column: "c".into(),
            values: vec!["O'Neil".into()],
            collation: Some(bin),
        }));
        assert_eq!(
            sql_text::predicate(&mut Tsql, &p).unwrap(),
            format!(
                "CASE WHEN (UPPER(RTRIM([c] COLLATE {bin})) COLLATE {bin} IN (N'O''NEIL') OR ([c] COLLATE {bin}) LIKE \
                 N'%[^ -~]%') THEN 0 ELSE 1 END = 1"
            )
        );
    }
}
