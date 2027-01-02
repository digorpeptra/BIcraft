//! PostgreSQL SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation.
//!
//! Identifiers are double-quoted (`"` doubled inside). A folded filter compares with numbers,
//! `TRUE`/`FALSE` and dates (`make_date(y, m, d)`) written from typed values; a text literal is
//! `'…'` with `'` doubled, or `E'…'` with `\` and `'` escaped when it holds a backslash, so it
//! reads the same whatever `standard_conforming_strings` says, and it compares under
//! `COLLATE "C"` (byte equality, as M's ordinal comparison). Sorts write `NULLS FIRST` ascending
//! and `NULLS LAST` descending, M's order (PostgreSQL's default puts nulls last ascending).
//!
//! Amazon Redshift, an older PostgreSQL dialect, gets its own literals and comparisons
//! ([`select_redshift`]): dates as `CAST('yyyy-mm-dd' AS DATE)` (no `make_date`), a backslash as
//! `CHR(92)` (whether it escapes in a literal is not documented, and `E'…'` neither), text
//! compared through `COLLATE(column, 'case_sensitive')` (no `COLLATE "C"` clause), and its own
//! navigation listing ([`REDSHIFT_OBJECTS`]).
//!
//! Vertica ([`select_vertica`]) writes dates and backslashes as Redshift does (`make_date` and
//! `COLLATE` are PostgreSQL's), and compares text as it is: Vertica has no `COLLATE` clause, and
//! its default locale (`en_US@collation=binary`) compares strings byte by byte. Its tables and
//! views come from its own catalogue ([`VERTICA_OBJECTS`]).
//!
//! IBM Netezza ([`select_netezza`]) writes dates and backslashes as Vertica does and compares
//! text as it is; it folds columns, filters and row limits only (no sort, no grouping, no join),
//! its tables and views from its catalogue views ([`NETEZZA_OBJECTS`]).
//!
//! Data Virtuality ([`select_datavirtuality`]) runs its own SQL (SQL-92 DML, `LIMIT`): dates as
//! `CAST('yyyy-mm-dd' AS DATE)`, no text constant (the collation it compares text under is not
//! documented, so no text comparison is folded); it folds columns, filters and row limits only,
//! its tables and views from `information_schema.tables` ([`DATAVIRTUALITY_OBJECTS`]).

#[cfg(test)]
use bicraft_data::connect::Pred;
use bicraft_data::connect::{
    AggFn, Arg, Change, CmpOp, Grouping, ListFn, Literal, RemoteColumn, RemoteQuery, RemoteType, RowKind,
    RowSql,
};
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
            let hex = bicraft_env::encode::hex(b);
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
        Literal::DateTime {
            year,
            month,
            day,
            millis,
            offset_minutes: None,
        } => {
            let (s, ms) = (millis / 1000, millis % 1000);
            let (h, mi, s) = (s / 3600, s / 60 % 60, s % 60);
            format!("make_timestamp({year}, {month}, {day}, {h}, {mi}, {s}.{ms:03})")
        }
        Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
        Literal::Fraction { digits, float: true } => format!("'{digits}'::float8"),
        Literal::Fraction { digits, .. } => digits.clone(),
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

/// Amazon Redshift's text literal: `'…'` with `'` doubled, each backslash written as `CHR(92)`
/// so the literal reads the same whether Redshift takes `\` as an escape or not.
fn redshift_text(t: &str) -> Result<String, String> {
    chr_text(t, "Amazon Redshift")
}

/// A text literal of `product` with each backslash written as `CHR(92)` ([`redshift_text`]).
fn chr_text(t: &str, product: &str) -> Result<String, String> {
    if t.contains('\0') {
        return Err(format!("{product} text cannot hold a NUL character"));
    }
    let parts: Vec<String> = t
        .split('\\')
        .map(|p| format!("'{}'", p.replace('\'', "''")))
        .collect();
    Ok(if parts.len() == 1 {
        parts.concat()
    } else {
        format!("({})", parts.join(" || CHR(92) || "))
    })
}

/// The dialect of [`sql_text`]. PostgreSQL takes `NaN` for greater than every number (PostgreSQL
/// documentation, *Numeric Types*, "Floating-Point Types"), where M finds it greater than nothing:
/// a comparison that would keep it says it is not `NaN`. Both sort it after the numbers, group it
/// and join it with itself.
#[derive(Default)]
struct Pg {
    /// The columns in scope that may hold `NaN` (`double precision`, `numeric`).
    may_be_nan: Vec<String>,
}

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

    fn scope(&mut self, columns: &[RemoteColumn]) {
        let may = |c: &&RemoteColumn| matches!(c.ty, RemoteType::Double | RemoteType::Decimal);
        self.may_be_nan = columns.iter().filter(may).map(|c| c.name.clone()).collect();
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

    fn ordered(&self, column: &str, op: CmpOp, comparison: String) -> String {
        if matches!(op, CmpOp::Gt | CmpOp::Ge) && self.may_be_nan.iter().any(|c| c == column) {
            format!("({comparison} AND {} <> 'NaN')", ident(column))
        } else {
            comparison
        }
    }

    /// `COALESCE(a, x) = COALESCE(b, x) AND (a IS NULL) = (b IS NULL)`: two equalities, by which
    /// PostgreSQL hashes the rows (and makes a `FULL JOIN`, which takes no other condition), where
    /// `IS NOT DISTINCT FROM` compares every pair.
    fn same(&self, a: &str, b: &str, ty: RemoteType) -> String {
        let blank = match ty {
            RemoteType::Text => "''",
            RemoteType::Logical => "FALSE",
            RemoteType::Date => "make_date(1, 1, 1)",
            _ => "0",
        };
        format!("COALESCE({a}, {blank}) = COALESCE({b}, {blank}) AND ({a} IS NULL) = ({b} IS NULL)")
    }

    /// Under `COLLATE "C"`, whose case mapping changes ASCII letters only, whatever the
    /// database's locale.
    fn upper(&self, operand: &str) -> String {
        format!("UPPER({operand} COLLATE \"C\")")
    }

    /// (`operand` is under `COLLATE "C"`, whose ranges are of code points)
    fn beyond_ascii(&self, operand: &str) -> Option<String> {
        Some(format!("({operand}) ~ '[^ -~]'"))
    }
}

/// Amazon Redshift's dialect of [`sql_text`].
#[derive(Default)]
struct Redshift {
    /// The text columns in scope.
    texts: Vec<String>,
}

/// `operand` compared case-sensitively whatever the collation of its database or column (Redshift's `COLLATE` function).
fn case_sensitive(operand: &str) -> String {
    format!("COLLATE({operand}, 'case_sensitive')")
}

impl Dialect for Redshift {
    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        Ok(match v {
            Literal::Text(t) => redshift_text(t)?,
            Literal::Date { year, month, day } => format!("CAST('{year:04}-{month:02}-{day:02}' AS DATE)"),
            other => literal(other)?,
        })
    }

    /// Text compared case-sensitively whatever the database's collation (Redshift's `COLLATE`
    /// function; it has no `COLLATE "C"` clause).
    fn operand(&self, column: &str, value: &Literal) -> String {
        match value {
            Literal::Text(_) => case_sensitive(&ident(column)),
            _ => ident(column),
        }
    }

    fn scope(&mut self, columns: &[RemoteColumn]) {
        let texts = columns.iter().filter(|c| c.ty == RemoteType::Text);
        self.texts = texts.map(|c| c.name.clone()).collect();
    }

    /// (a database or a column of `CASE_INSENSITIVE` groups `a` with `A`, and shows either)
    fn grouped_as(&self, column: &str) -> Option<String> {
        self.texts
            .iter()
            .any(|c| c == column)
            .then(|| case_sensitive(&ident(column)))
    }

    /// (it joins them too)
    fn joined_key(&self, key: String, ty: RemoteType) -> String {
        if ty == RemoteType::Text {
            case_sensitive(&key)
        } else {
            key
        }
    }
}

/// Vertica's dialect of [`sql_text`].
struct Vertica;

impl Dialect for Vertica {
    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        Ok(match v {
            Literal::Text(t) => chr_text(t, "Vertica")?,
            Literal::Date { year, month, day } => format!("CAST('{year:04}-{month:02}-{day:02}' AS DATE)"),
            other => literal(other)?,
        })
    }

    /// Text compared as it is (the default locale's binary collation).
    fn operand(&self, column: &str, _value: &Literal) -> String {
        ident(column)
    }
}

/// IBM Netezza's dialect of [`sql_text`].
struct Netezza;

impl Dialect for Netezza {
    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        Ok(match v {
            Literal::Text(t) => chr_text(t, "Netezza")?,
            Literal::Date { year, month, day } => format!("CAST('{year:04}-{month:02}-{day:02}' AS DATE)"),
            other => literal(other)?,
        })
    }

    /// Text compared as it is.
    fn operand(&self, column: &str, _value: &Literal) -> String {
        ident(column)
    }
}

/// Data Virtuality's dialect of [`sql_text`].
struct DataVirtuality;

impl Dialect for DataVirtuality {
    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    /// No text constant: a text comparison is not folded (the source's `folds_filter`).
    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        Ok(match v {
            Literal::Text(_) => return Err("Data Virtuality: a text comparison is not folded".into()),
            Literal::Date { year, month, day } => format!("CAST('{year:04}-{month:02}-{day:02}' AS DATE)"),
            other => literal(other)?,
        })
    }

    fn operand(&self, column: &str, _value: &Literal) -> String {
        ident(column)
    }
}

/// The texts of a grouping's row expressions in each dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Texts {
    Pg,
    Redshift,
    Vertica,
}

/// The `FROM` text of a [`RemoteQuery::union`]: `(SELECT … FROM t1 … UNION ALL SELECT … FROM t2
/// …) AS bicraft_union`, `names` holding each branch's quoted table name and `columns` the
/// columns each table has.
pub fn union(q: &RemoteQuery, names: &[String], columns: &[RemoteColumn]) -> Result<String, String> {
    let mut d = Pg::default();
    d.scope(columns);
    sql_text::union_all(&mut d, &q.union, names, true)
}

/// The rows of the statement `sql`, whose columns are `columns`, as a table, after `change`
/// ([`RemoteQuery::rows`]); and its columns.
pub fn rows(
    sql: &str,
    columns: &[RemoteColumn],
    change: Option<&Change>,
) -> Result<(String, Vec<RemoteColumn>), String> {
    sql_text::rows(
        &mut Pg::default(),
        sql,
        columns,
        change,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
    )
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
        &mut Pg::default(),
        q,
        table,
        columns,
        joined,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |d, g, from, all| grouped(d, Texts::Pg, q, g, from, all),
    )
}

/// [`select`] in Amazon Redshift's dialect (the module's notes).
pub fn select_redshift(
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
) -> Result<String, String> {
    sql_text::select_limit(
        &mut Redshift::default(),
        q,
        table,
        columns,
        joined,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |d, g, from, all| grouped(d, Texts::Redshift, q, g, from, all),
    )
}

/// [`select`] in Vertica's dialect (the module's notes).
pub fn select_vertica(
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
) -> Result<String, String> {
    sql_text::select_limit(
        &mut Vertica,
        q,
        table,
        columns,
        joined,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |_, g, from, all| grouped(&mut Vertica, Texts::Vertica, q, g, from, all),
    )
}

/// [`select`] in IBM Netezza's dialect (the module's notes): no grouping.
pub fn select_netezza(
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
) -> Result<String, String> {
    sql_text::select_limit(
        &mut Netezza,
        q,
        table,
        columns,
        joined,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |_, _, _, _| Err("Netezza: a grouping does not fold".to_string()),
    )
}

/// [`select`] in Data Virtuality's dialect (the module's notes): no grouping.
pub fn select_datavirtuality(
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
) -> Result<String, String> {
    sql_text::select_limit(
        &mut DataVirtuality,
        q,
        table,
        columns,
        joined,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |_, _, _, _| Err("Data Virtuality: a grouping does not fold".to_string()),
    )
}

/// `SELECT keys, aggregates FROM table [WHERE …] GROUP BY keys`: sums of whole numbers are cast
/// to `bigint` (PostgreSQL sums `bigint` as `numeric`), counts are `bigint`; without keys,
/// `HAVING COUNT(*) > 0` (no row for no rows, as M). A row expression with a double among its
/// parts casts every column to `double precision` (a constant that is not whole too); otherwise
/// its whole numbers are cast to `bigint` (an `integer` product overflows at 2^31), the columns
/// and constants of its conditions too, and its decimals stay exact `numeric`
/// ([`bicraft_data::connect::RowExpr::sql_typed`]), its texts in the dialect `texts` names.
fn grouped<D: Dialect>(
    d: &mut D,
    texts: Texts,
    q: &RemoteQuery,
    g: &Grouping,
    table: &str,
    columns: &[RemoteColumn],
) -> Result<String, String> {
    let mut items: Vec<String> = Vec::new();
    for k in &g.keys {
        items.push(sql_text::key_item(d, find_column(columns, k)?));
    }
    for a in &g.aggregates {
        let e = match &a.function {
            AggFn::Sum(c) => {
                let c = find_column(columns, c)?;
                // `SUM` of a `bigint` is a `numeric`, which may be past one
                let narrow = !q.wide_sums && c.ty == RemoteType::Int64;
                if narrow || matches!(c.ty, RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32) {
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
                // M computes whole numbers as doubles, which overflow nothing
                let kind = if q.wide_sums && kind == RowKind::Whole {
                    RowKind::Double
                } else {
                    kind
                };
                let value = |c: &str, ty: RemoteType, kind: RowKind| match (kind, ty) {
                    (RowKind::Double, _) => format!("CAST({} AS double precision)", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS bigint)", ident(c)),
                };
                let real = |x: f64| format!("CAST({x} AS double precision)");
                let int = |n: i64| format!("CAST({n} AS bigint)");
                let units = |e: &str| format!("CAST(CAST(({e}) * 10000 AS bigint) AS double precision)");
                let whole = |e: &str| format!("CAST({e} AS bigint)");
                // texts compared as a filter compares them: byte equality (`COLLATE "C"`,
                // Redshift's case-sensitive `COLLATE` function, Vertica's binary collation)
                let text_column = |c: &RemoteColumn| {
                    let any = Literal::Text(String::new());
                    match texts {
                        Texts::Pg => operand(&c.name, &any),
                        Texts::Redshift => Redshift::default().operand(&c.name, &any),
                        Texts::Vertica => Vertica.operand(&c.name, &any),
                    }
                };
                let text = |t: &str| match texts {
                    Texts::Pg => text_literal(t),
                    Texts::Redshift => redshift_text(t),
                    Texts::Vertica => chr_text(t, "Vertica"),
                };
                let date = |v: &Literal| match texts {
                    Texts::Pg => literal(v),
                    Texts::Redshift => Redshift::default().literal(v),
                    Texts::Vertica => Vertica.literal(v),
                };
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
                    text_column: &text_column,
                    date: &date,
                    date_column: &|c: &RemoteColumn| ident(&c.name),
                    nan: match texts {
                        // (Vertica compares NaN as M does; Redshift has not been asked)
                        Texts::Pg => "'NaN'",
                        Texts::Redshift | Texts::Vertica => "",
                    },
                    wide_int: "",
                    wide_decimal: "",
                };
                let e = e.sql_typed(kind, columns, &w, &int)?;
                let e = match f {
                    // of doubles: the middle value, or the mean of the middle two
                    ListFn::Median => format!("percentile_cont(0.5) WITHIN GROUP (ORDER BY {e})"),
                    // (of numbers of any kind, in double precision, as M's)
                    ListFn::Average => format!("avg(CAST({e} AS double precision))"),
                    f => format!("{}({e})", f.sql()),
                };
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

/// A native query as a derived table, so the steps that fold after it read from it: on lines of
/// its own, so a comment ending the query does not swallow the closing parenthesis.
pub fn derived(query: &str) -> String {
    format!("(\n{query}\n) AS {}", ident("_"))
}

/// The columns of a table, without rows (only described, never run).
pub fn columns(table: &str) -> String {
    format!("SELECT * FROM {table} LIMIT 0")
}

/// [`PLAIN_OBJECTS`], and of each the numbers (`attnum`, joined by commas) of its columns whose
/// collation is not deterministic (`pg_collation.collisdeterministic`, PostgreSQL 12: texts of
/// unlike bytes may be equal under it), looked for only where the database has such a collation;
/// the collations are read once, not for each table.
pub const OBJECTS: &str = "SELECT n.nspname, c.relname, c.relkind::text, \
     CASE WHEN EXISTS (SELECT 1 FROM pg_catalog.pg_collation AS d \
     WHERE to_jsonb(d) ->> 'collisdeterministic' = 'false') THEN \
     (SELECT string_agg(a.attnum::text, ',') FROM pg_catalog.pg_attribute AS a \
     WHERE a.attrelid = c.oid AND a.attnum > 0 AND a.attcollation = ANY (ARRAY(\
     SELECT d.oid FROM pg_catalog.pg_collation AS d \
     WHERE to_jsonb(d) ->> 'collisdeterministic' = 'false'))) END, \
     CASE WHEN c.relkind IN ('r', 'm') AND NOT c.relhassubclass AND current_setting('server_version_num')::int >= 140000 \
     AND (SELECT a.amname FROM pg_catalog.pg_am AS a WHERE a.oid = c.relam) = 'heap' THEN c.relpages END \
     FROM pg_catalog.pg_class AS c \
     JOIN pg_catalog.pg_namespace AS n ON n.oid = c.relnamespace \
     WHERE c.relkind IN ('r', 'p', 'f', 'v', 'm') AND NOT c.relispartition \
     AND n.nspname <> 'information_schema' AND n.nspname NOT LIKE 'pg\\_%' \
     AND has_table_privilege(c.oid, 'SELECT') ORDER BY 1, 2";

/// The columns, by their table's `oid` and their number, whose collation finds unlike texts equal (as in [`OBJECTS`]),
/// and `0`, `0`, as a statement's answer describes a column it computes, when the database has such a collation: what a
/// statement of the user's own may give.
pub const LOOSE_COLUMNS: &str = "WITH d AS (SELECT d.oid FROM pg_catalog.pg_collation AS d \
     WHERE to_jsonb(d) ->> 'collisdeterministic' = 'false') \
     SELECT '0', '0' WHERE EXISTS (SELECT 1 FROM d) \
     UNION ALL SELECT a.attrelid::text, a.attnum::text FROM pg_catalog.pg_attribute AS a \
     WHERE a.attnum > 0 AND a.attcollation IN (SELECT d.oid FROM d)";

/// The tables, partitioned tables, foreign tables, views and materialized views the user may
/// read, outside the system schemas and without the partitions of a partitioned table: what a
/// server that refuses [`OBJECTS`] is asked (one that speaks PostgreSQL's protocol without all of
/// its catalogue).
pub const PLAIN_OBJECTS: &str = "SELECT n.nspname, c.relname, c.relkind::text FROM pg_catalog.pg_class AS c \
     JOIN pg_catalog.pg_namespace AS n ON n.oid = c.relnamespace \
     WHERE c.relkind IN ('r', 'p', 'f', 'v', 'm') AND NOT c.relispartition \
     AND n.nspname <> 'information_schema' AND n.nspname NOT LIKE 'pg\\_%' \
     AND has_table_privilege(c.oid, 'SELECT') ORDER BY 1, 2";

/// The columns of a table that hold no null (a null and the name), then those of each unique index
/// over columns alone and every row (the index's name and the column's): of a table, partitioned
/// or not, whose rows are all its own (an inheriting table's need not follow its parent's keys),
/// from `pg_attribute` and `pg_index`.
pub fn table_keys(schema: &str, item: &str) -> Result<String, String> {
    let of = "FROM pg_catalog.pg_class AS c JOIN pg_catalog.pg_namespace AS n ON n.oid = c.relnamespace \
         JOIN pg_catalog.pg_attribute AS a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped";
    let named = format!(
        "n.nspname = {} AND c.relname = {} AND (c.relkind = 'p' OR (c.relkind = 'r' AND NOT c.relhassubclass))",
        text_literal(schema)?,
        text_literal(item)?
    );
    Ok(format!(
        "SELECT NULL::text, a.attname::text {of} WHERE {named} AND a.attnotnull \
         UNION ALL SELECT i.indexrelid::text, a.attname::text {of} \
         JOIN pg_catalog.pg_index AS i ON i.indrelid = c.oid AND a.attnum = ANY (i.indkey[0:i.indnkeyatts - 1]) \
         WHERE {named} AND i.indisunique AND i.indisvalid AND i.indpred IS NULL AND i.indexprs IS NULL \
         ORDER BY 1, 2"
    ))
}

/// Amazon Redshift's tables, views and external tables (`SVV_TABLES`, which Redshift recommends
/// over `pg_class`, has no `relispartition` and lists external tables) of the database, outside
/// `information_schema` and the `pg_` system schemas: schema, name, `table_type`.
pub const REDSHIFT_OBJECTS: &str = "SELECT table_schema, table_name, table_type FROM svv_tables \
     WHERE table_catalog = current_database() AND table_schema <> 'information_schema' \
     AND SUBSTRING(table_schema, 1, 3) <> 'pg_' ORDER BY 1, 2";

/// Vertica's tables and views the user may see (Vertica's documentation, system tables
/// `V_CATALOG.TABLES` and `V_CATALOG.VIEWS`), without its system tables and views and the
/// session's temporary tables: schema, name, `TABLE` or `VIEW`.
pub const VERTICA_OBJECTS: &str = "SELECT table_schema, table_name, 'TABLE' FROM v_catalog.tables \
     WHERE NOT is_system_table AND NOT is_temp_table \
     UNION ALL SELECT table_schema, table_name, 'VIEW' FROM v_catalog.views WHERE NOT is_system_view \
     ORDER BY 1, 2";

/// IBM Netezza's tables and views of the current database (its catalogue views `_V_TABLE` and
/// `_V_VIEW`): schema, name, `TABLE` or `VIEW`.
pub const NETEZZA_OBJECTS: &str = "SELECT SCHEMA, TABLENAME, 'TABLE' FROM _V_TABLE WHERE OBJTYPE = 'TABLE' \
     UNION ALL SELECT SCHEMA, VIEWNAME, 'VIEW' FROM _V_VIEW WHERE OBJTYPE = 'VIEW' ORDER BY 1, 2";

/// Data Virtuality's tables and views of the virtual database the user may see (its documented
/// `information_schema.tables`), without its system tables and views: schema, name, `BASE TABLE`
/// or `VIEW`.
pub const DATAVIRTUALITY_OBJECTS: &str = "SELECT table_schema, table_name, table_type FROM information_schema.tables \
     WHERE table_type IN ('BASE TABLE', 'VIEW') ORDER BY 1, 2";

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
    use bicraft_data::connect::{
        Aggregate, Branch, Join, JoinKey, JoinKind, JoinRule, RowCond, RowExpr, SortKey,
    };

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

    /// Two nulls match, each kind of join is written, and the rows of a query are read as a table.
    /// A text in any case, whatever is beyond ASCII with it, and the rows a condition does not keep.
    #[test]
    fn texts_in_any_case_and_contraries() {
        let p = Pred::Not(Box::new(Pred::AnyCase {
            column: "c".into(),
            values: vec!["O'Neil".into()],
            collation: None,
        }));
        assert_eq!(
            sql_text::predicate(&mut Pg::default(), &p).unwrap(),
            "CASE WHEN (UPPER(RTRIM(\"c\") COLLATE \"C\") IN ('O''NEIL') OR (\"c\" COLLATE \"C\") ~ '[^ -~]') THEN 0 ELSE 1 END = 1"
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
        let moment = Literal::DateTime {
            year: 2024,
            month: 2,
            day: 29,
            millis: 45_296_007,
            offset_minutes: None,
        };
        let sql = sql_text::predicate(&mut Pg::default(), &among).unwrap();
        assert_eq!(
            sql,
            "\"k\" IN (SELECT \"id\" FROM T WHERE \"id\" IS NOT NULL AND \"w\" >= '2.5'::float8)"
        );
        let sql = sql_text::predicate(&mut Pg::default(), &at("a", fraction("2.5", false))).unwrap();
        assert_eq!(sql, "\"a\" >= 2.5");
        let sql = sql_text::predicate(&mut Pg::default(), &at("m", moment)).unwrap();
        assert_eq!(sql, "\"m\" >= make_timestamp(2024, 2, 29, 12, 34, 56.007)");
    }

    #[test]
    fn rows_of_a_query_and_the_kinds_of_a_join() {
        let key = JoinKey {
            left: "id".into(),
            right: "cid".into(),
            alias: "k".into(),
            collation: None,
            upper: None,
        };
        let joined = |kind: JoinKind, columns: Vec<(String, String)>| RemoteQuery {
            columns: Some(vec!["id".into()]),
            joins: vec![Join {
                table: vec!["c".into()],
                filter: vec![],
                keys: vec![key.clone()],
                columns,
            }],
            join_rules: vec![(0, JoinRule { kind, nulls: vec![0] })],
            ..Default::default()
        };
        let of = |name: &str, ty: RemoteType| RemoteColumn {
            name: name.into(),
            ty,
            ..cols()[0].clone()
        };
        let c = [(
            "c".to_string(),
            vec![of("cid", RemoteType::Int32), of("name", RemoteType::Text)],
        )];
        let sql = |q: &RemoteQuery| select(q, "t", &cols(), &c).unwrap();
        assert_eq!(
            sql(&joined(JoinKind::Right, vec![("name".into(), "cname".into())])),
            "SELECT \"id\", \"cname\" FROM t RIGHT JOIN (SELECT \"cid\" AS \"k\", \"name\" AS \"cname\" FROM c) AS \"bicraft_join0\" ON COALESCE(\"id\", 0) = COALESCE(\"k\", 0) AND (\"id\" IS NULL) = (\"k\" IS NULL)"
        );
        assert_eq!(
            sql(&joined(JoinKind::Anti, vec![])),
            "SELECT \"id\" FROM t WHERE NOT EXISTS (SELECT 1 FROM (SELECT \"cid\" AS \"k\" FROM c) AS \"bicraft_join0\" WHERE COALESCE(\"id\", 0) = COALESCE(\"k\", 0) AND (\"id\" IS NULL) = (\"k\" IS NULL))"
        );
        let change = Change::Unpivot {
            columns: vec!["id".into(), "big".into()],
            attribute: "a".into(),
            value: "v".into(),
        };
        let (text, columns) = rows("SELECT 1", &cols(), Some(&change)).unwrap();
        assert!(
            text.contains(
                "CASE \"bicraft_names\".\"bicraft_at\" WHEN 0 THEN \"id\" WHEN 1 THEN \"big\" END IS NOT NULL"
            ),
            "{text}"
        );
        assert!(columns.iter().any(|c| c.name == "v") && !columns.iter().any(|c| c.name == "big"));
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
                    collation: None,
                    upper: None,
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

    /// The same within a row expression: `SUMX(FILTER(t, t[x] > 5), 1)`, and between two columns.
    #[test]
    fn a_condition_of_a_row_leaves_nan_out_as_m_does() {
        let columns = vec![
            column("x", oid::FLOAT8),
            column("w", oid::FLOAT8),
            column("id", oid::INT4),
        ];
        let c = |n: &str| RowExpr::Coalesce(Box::new(RowExpr::Column(n.into())), Box::new(RowExpr::Int(0)));
        let sent = |a: RowExpr, op, b: RowExpr| {
            let row = RowExpr::Where(Box::new(RowCond::Compare(a, op, b)), Box::new(RowExpr::Int(1)));
            let q = RemoteQuery {
                group: Some(Grouping {
                    keys: vec![],
                    aggregates: vec![Aggregate {
                        name: "s".into(),
                        function: AggFn::Row(ListFn::Sum, row),
                    }],
                }),
                ..Default::default()
            };
            select(&q, "t", &columns, &[]).unwrap()
        };
        let nan = |n: &str, op: &str| {
            format!("(COALESCE(CAST(\"{n}\" AS double precision), CAST(0 AS bigint))) {op} 'NaN')")
        };
        let five = || RowExpr::Int(5);
        for (sql, want) in [
            (sent(c("x"), CmpOp::Gt, five()), Some(nan("x", "<>"))),
            (sent(five(), CmpOp::Le, c("x")), Some(nan("x", "<>"))),
            (sent(c("x"), CmpOp::Ge, c("w")), Some(nan("x", "<>"))),
            (sent(c("x"), CmpOp::Eq, c("w")), Some(nan("x", "<>"))),
            (sent(c("x"), CmpOp::Ne, c("w")), Some(nan("x", "="))),
            (sent(c("x"), CmpOp::Lt, five()), None),
            (sent(c("x"), CmpOp::Eq, five()), None),
            (sent(c("id"), CmpOp::Gt, five()), None),
        ] {
            assert_eq!(sql.contains("'NaN'"), want.is_some(), "{sql}");
            assert!(want.is_none_or(|w| sql.contains(&w)), "{sql}");
        }
    }

    /// `NaN` is above every number in PostgreSQL, in M above none: a condition that would keep it
    /// says it is not one, over the table, a union's branches, a joined table and the groups; the
    /// conditions that keep it neither here nor there are left as they are.
    #[test]
    fn a_comparison_leaves_nan_out_as_m_does() {
        let columns = vec![
            column("x", oid::FLOAT8),
            column("w", oid::NUMERIC),
            column("id", oid::INT4),
        ];
        let compare = |c: &str, op| Pred::Compare {
            column: c.into(),
            op,
            value: Literal::Int(5),
        };
        let filter = vec![
            compare("x", CmpOp::Gt),
            compare("w", CmpOp::Ge),
            compare("x", CmpOp::Lt),
            compare("id", CmpOp::Gt),
        ];
        let kept = "(\"x\" > 5 AND \"x\" <> 'NaN') AND (\"w\" >= 5 AND \"w\" <> 'NaN') AND \"x\" < 5 \
                    AND \"id\" > 5";
        let q = RemoteQuery {
            columns: Some(vec!["id".into()]),
            filter: filter.clone(),
            ..Default::default()
        };
        assert_eq!(
            select(&q, "t", &columns, &[]).unwrap(),
            format!("SELECT \"id\" FROM t WHERE {kept}")
        );
        let branch = |t: &str| Branch {
            table: vec![t.into()],
            columns: vec!["id".into()],
            filter: filter.clone(),
        };
        let q = RemoteQuery {
            union: vec![branch("a"), branch("b")],
            ..Default::default()
        };
        assert_eq!(
            union(&q, &["a".into(), "b".into()], &columns).unwrap(),
            format!(
                "(SELECT \"id\" FROM a WHERE {kept} UNION ALL SELECT \"id\" FROM b WHERE {kept}) AS \
                 \"bicraft_union\""
            )
        );
        // the joined table's `x` is a text, its `y` a number
        let q = RemoteQuery {
            joins: vec![Join {
                table: vec!["j".into()],
                filter: vec![Pred::NotNull("y".into()), compare("y", CmpOp::Ge)],
                keys: vec![JoinKey {
                    left: "x".into(),
                    right: "y".into(),
                    alias: "k".into(),
                    collation: None,
                    upper: None,
                }],
                columns: vec![("x".into(), "name".into())],
            }],
            group: Some(Grouping {
                keys: vec!["name".into()],
                aggregates: vec![Aggregate {
                    name: "s".into(),
                    function: AggFn::Sum("x".into()),
                }],
            }),
            having: vec![compare("s", CmpOp::Gt)],
            ..Default::default()
        };
        let joined = vec![column("x", oid::TEXT), column("y", oid::FLOAT8)];
        assert_eq!(
            select(&q, "t", &columns, &[("j".into(), joined)]).unwrap(),
            "SELECT \"name\", \"s\" FROM (SELECT \"name\", SUM(\"x\") AS \"s\" FROM t LEFT JOIN (SELECT \
             \"y\" AS \"k\", \"x\" AS \"name\" FROM j WHERE \"y\" IS NOT NULL AND (\"y\" >= 5 AND \"y\" \
             <> 'NaN')) AS \"bicraft_join0\" ON \"x\" = \"k\" GROUP BY \"name\") AS \"bicraft_groups\" WHERE (\"s\" > 5 \
             AND \"s\" <> 'NaN')"
        );
    }

    /// M adds whole numbers as doubles: a sum past 64 bits is no error, nor is a product.
    #[test]
    fn wide_sums_are_not_cast_to_64_bits() {
        use bicraft_data::connect::{ListFn, RowExpr};
        let mut q = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: ["big", "id"]
                    .iter()
                    .map(|c| Aggregate {
                        name: format!("s{c}"),
                        function: AggFn::Sum((*c).into()),
                    })
                    .chain([Aggregate {
                        name: "p".into(),
                        function: AggFn::Row(
                            ListFn::Sum,
                            RowExpr::Mul(
                                Box::new(RowExpr::Column("big".into())),
                                Box::new(RowExpr::Column("id".into())),
                            ),
                        ),
                    }])
                    .collect(),
            }),
            ..Default::default()
        };
        let narrow = select(&q, "t", &cols(), &[]).unwrap();
        assert!(narrow.contains("CAST(SUM(\"big\") AS bigint)"), "{narrow}");
        q.wide_sums = true;
        assert_eq!(
            select(&q, "t", &cols(), &[]).unwrap(),
            "SELECT SUM(\"big\") AS \"sbig\", CAST(SUM(\"id\") AS bigint) AS \"sid\", SUM(CAST(\"big\" AS \
             double precision) * CAST(\"id\" AS double precision)) AS \"p\" FROM t HAVING COUNT(*) > 0"
        );
    }

    /// M's average is a double: the server's own of whole numbers is a decimal.
    #[test]
    fn an_average_is_made_in_double_precision() {
        use bicraft_data::connect::{ListFn, RowExpr};
        let q = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: vec![Aggregate {
                    name: "a".into(),
                    function: AggFn::Row(ListFn::Average, RowExpr::Column("big".into())),
                }],
            }),
            ..Default::default()
        };
        let sql = select(&q, "t", &cols(), &[]).unwrap();
        assert!(
            sql.contains("avg(CAST(") && sql.contains(" AS double precision))"),
            "{sql}"
        );
    }

    /// `NaN` is over every number there and over none for M, on either side of a comparison of two columns.
    #[test]
    fn two_columns_are_compared_as_numbers() {
        let col = |name: &str| RemoteColumn {
            name: name.into(),
            ty: RemoteType::Double,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        };
        let sql = |op| {
            let q = RemoteQuery {
                filter: vec![Pred::Columns {
                    left: "a".into(),
                    op,
                    right: "b".into(),
                }],
                ..Default::default()
            };
            select(&q, "t", &[col("a"), col("b")], &[]).unwrap()
        };
        let less = sql(CmpOp::Lt);
        assert!(
            less.contains("\"a\" <> 'NaN'") && less.contains("\"b\" <> 'NaN'"),
            "{less}"
        );
        // (it is another than any)
        assert!(!sql(CmpOp::Ne).contains("NaN"));
    }

    /// A Redshift whose database ignores case groups `a` with `A`, and joins them: neither does M.
    #[test]
    fn redshift_groups_and_joins_texts_as_they_are() {
        use bicraft_data::connect::Aggregate;
        let text = |name: &str| RemoteColumn {
            name: name.into(),
            ty: RemoteType::Text,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        };
        let q = RemoteQuery {
            group: Some(Grouping {
                keys: vec!["City".into()],
                aggregates: vec![Aggregate {
                    name: "n".into(),
                    function: AggFn::Rows,
                }],
            }),
            joins: vec![Join {
                table: vec!["l".into()],
                filter: vec![],
                keys: vec![JoinKey {
                    left: "Code".into(),
                    right: "Land".into(),
                    collation: None,
                    upper: None,
                    alias: "k".into(),
                }],
                columns: vec![],
            }],
            ..Default::default()
        };
        let joined = [("l".to_string(), vec![text("Land")])];
        let sql = select_redshift(&q, "t", &[text("City"), text("Code")], &joined).unwrap();
        for part in [
            "SELECT COLLATE(\"City\", 'case_sensitive') AS \"City\"",
            "GROUP BY COLLATE(\"City\", 'case_sensitive')",
            "COLLATE(\"Code\", 'case_sensitive')",
            "COLLATE(\"Land\", 'case_sensitive')",
        ] {
            assert!(sql.contains(part), "{part}: {sql}");
        }
    }

    #[test]
    fn redshift_writes_a_row_expressions_texts_in_its_dialect() {
        use bicraft_data::connect::{ListFn, RowCond, RowExpr};
        let cond = RowCond::Texts("na\"me".into(), vec!["a\\b".into()]);
        let q = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: vec![Aggregate {
                    name: "s".into(),
                    function: AggFn::Row(
                        ListFn::Sum,
                        RowExpr::Where(Box::new(cond), Box::new(RowExpr::Column("id".into()))),
                    ),
                }],
            }),
            ..Default::default()
        };
        let pg = select(&q, "t", &cols(), &[]).unwrap();
        assert!(pg.contains("COLLATE \"C\"") && pg.contains("E'a\\\\b'"), "{pg}");
        let rs = select_redshift(&q, "t", &cols(), &[]).unwrap();
        assert!(rs.contains("COLLATE(\"na\"\"me\", 'case_sensitive')"), "{rs}");
        assert!(rs.contains("CHR(92)"), "{rs}");
        assert!(!rs.contains("COLLATE \"C\"") && !rs.contains("E'"), "{rs}");
        // Vertica: the backslash as CHR(92), the column as it is
        let v = select_vertica(&q, "t", &cols(), &[]).unwrap();
        assert!(v.contains("\"na\"\"me\"") && v.contains("CHR(92)"), "{v}");
        assert!(!v.contains("COLLATE") && !v.contains("E'"), "{v}");
    }

    #[test]
    fn vertica_filters_write_dates_and_texts_in_its_dialect() {
        let q = RemoteQuery {
            filter: vec![
                Pred::Compare {
                    column: "day".into(),
                    op: CmpOp::Ge,
                    value: Literal::Date {
                        year: 2026,
                        month: 1,
                        day: 5,
                    },
                },
                Pred::Compare {
                    column: "na\"me".into(),
                    op: CmpOp::Eq,
                    value: Literal::Text("a\\b'".into()),
                },
            ],
            ..Default::default()
        };
        let v = select_vertica(&q, "t", &cols(), &[]).unwrap();
        assert!(v.contains("\"day\" >= CAST('2026-01-05' AS DATE)"), "{v}");
        assert!(v.contains("\"na\"\"me\" = ('a' || CHR(92) || 'b''')"), "{v}");
        assert!(
            !v.contains("make_date") && !v.contains("COLLATE") && !v.contains("E'"),
            "{v}"
        );
    }
}
