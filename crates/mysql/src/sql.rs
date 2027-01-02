//! MySQL SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation.
//!
//! Identifiers are in backticks (a backtick doubled inside). Constants are written so that they
//! read the same whatever the session's `sql_mode` says (`ANSI_QUOTES`,
//! `NO_BACKSLASH_ESCAPES`): numbers, `TRUE`/`FALSE`, dates as `DATE 'YYYY-MM-DD'`, text as a
//! hexadecimal literal of its UTF-8 bytes with the `_utf8mb4` introducer. MySQL sorts nulls
//! first ascending and last descending, M's order, so sorts need no null clause.

#[cfg(test)]
use bicraft_data::connect::Pred;
use bicraft_data::connect::{
    AggFn, Arg, Change, CmpOp, Grouping, ListFn, Literal, RemoteColumn, RemoteQuery, RemoteType, RowKind,
    RowSql,
};
use bicraft_data::sql_text::{self, Dialect, find_column};

use crate::proto::Param;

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

/// A native query's parameter value as the value bound to its `?`: null, a logical as `TINYINT`
/// 1 or 0, a whole number up to 2^53 as a `BIGINT`, another finite number as a `DOUBLE`, a text
/// in utf8mb4, a binary value as a `BLOB`.
pub fn parameter(v: &Arg) -> Result<Param, String> {
    Ok(match v {
        Arg::Null => Param::Null,
        Arg::Logical(b) => Param::Logical(*b),
        Arg::Number(x) if !x.is_finite() => return Err("not a finite number".into()),
        Arg::Number(x) if x.fract() == 0.0 && x.abs() <= 9_007_199_254_740_992.0 => Param::Int(*x as i64),
        Arg::Number(x) => Param::Double(*x),
        Arg::Text(t) => Param::Text(t.clone()),
        Arg::Binary(b) => Param::Binary(b.clone()),
        _ => return Err("must be null, a logical, a number, a text or a binary value".into()),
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
            format!("TIMESTAMP '{year:04}-{month:02}-{day:02} {h:02}:{mi:02}:{s:02}.{ms:03}'")
        }
        Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
        // (a constant with an exponent is a double, one without a decimal)
        Literal::Fraction { digits, float: true } if !digits.contains('e') => format!("{digits}e0"),
        Literal::Fraction { digits, float } if *float || !digits.contains('e') => digits.clone(),
        Literal::Fraction { .. } => return Err("MySQL: a decimal of so many digits is not written".into()),
        Literal::Text(t) => text_literal(t),
        Literal::Date { year, month, day } => {
            if !(1..=9999).contains(year) {
                return Err(format!("the year {year} is outside MySQL's dates"));
            }
            format!("DATE '{year:04}-{month:02}-{day:02}'")
        }
    })
}

/// The dialect of [`sql_text`]. A server without the mode `NO_ZERO_DATE`, or with tables from before
/// it, may hold the zero date (`0000-00-00`), and one without `NO_ZERO_IN_DATE` a date whose month or day is zero
/// (`2020-00-10`): M reads both as null, where MySQL counts, groups, compares and sorts them as values (observed on
/// MySQL 8.0 and 8.4, 2026-12-24, and on MySQL 8.4 and MariaDB 11.8, 2027-01-01): what reads a column of dates says so.
#[derive(Default)]
struct MySql {
    /// The columns in scope that are dates or moments.
    days: Vec<String>,
    /// The query is M's, whose groups are its rows; DirectQuery brings two blank groups together.
    m: bool,
}

impl MySql {
    fn of(q: &RemoteQuery) -> MySql {
        MySql {
            m: q.wide_sums,
            ..MySql::default()
        }
    }

    fn is_day(&self, column: &str) -> bool {
        self.days.iter().any(|c| c == column)
    }

    /// The column `column`, null for a zero date.
    fn day(&self, column: &str) -> String {
        let c = ident(column);
        if self.is_day(column) {
            format!("CASE WHEN {} THEN {c} END", is_date(&c))
        } else {
            c
        }
    }
}

/// The condition that the column `c`, as it is written, is a date M reads, from 0001-01-01 on: `TO_DAYS` counts that one
/// 366, a year zero before it, and gives null for a zero month or day.
fn is_date(c: &str) -> String {
    format!("TO_DAYS({c}) >= 366")
}

impl Dialect for MySql {
    /// (unsigned there: less than nothing is an error)
    fn row_number(&self, order: &str) -> String {
        format!("CAST(ROW_NUMBER() OVER ({order}) AS SIGNED)")
    }
    fn scope(&mut self, columns: &[RemoteColumn]) {
        let day = |c: &&RemoteColumn| matches!(c.ty, RemoteType::Date | RemoteType::DateTime);
        self.days = columns.iter().filter(day).map(|c| c.name.clone()).collect();
    }

    fn scoped(
        &mut self,
        columns: &[RemoteColumn],
        write: &mut dyn FnMut(&mut dyn Dialect) -> Result<String, String>,
    ) -> Option<Result<String, String>> {
        let before = std::mem::take(&mut self.days);
        self.scope(columns);
        let written = write(self);
        self.days = before;
        Some(written)
    }

    fn ordered(&self, column: &str, op: CmpOp, comparison: String) -> String {
        // (beside the comparison itself, which an index serves)
        if self.is_day(column) && !matches!(op, CmpOp::Eq | CmpOp::Ne) {
            format!("({comparison} AND {})", is_date(&ident(column)))
        } else {
            comparison
        }
    }

    fn is_null(&self, column: &str, null: bool) -> String {
        let c = ident(column);
        match (self.is_day(column), null) {
            (true, true) => format!("COALESCE(TO_DAYS({c}), 0) < 366"),
            (true, false) => is_date(&c),
            (false, true) => format!("{c} IS NULL"),
            (false, false) => format!("{c} IS NOT NULL"),
        }
    }

    fn grouped_as(&self, column: &str) -> Option<String> {
        (self.m && self.is_day(column)).then(|| self.day(column))
    }

    fn read(&self, column: &str) -> String {
        self.day(column)
    }

    fn sort_key(&self, column: &str, _descending: bool, word: &str) -> String {
        format!("{} {word}", self.day(column))
    }

    /// The null-safe equality, which MySQL and MariaDB look up in an index as they do `=`.
    fn same(&self, a: &str, b: &str, _: RemoteType) -> String {
        format!("{a} <=> {b}")
    }

    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        literal(v)
    }

    /// `operand COLLATE collation`; a column of another character set than utf8mb4
    /// ([`crate::types::CONVERTED_BIN`]) as `CONVERT(operand USING utf8mb4) COLLATE utf8mb4_bin`.
    fn collate(&self, operand: &str, collation: &str) -> String {
        if collation == crate::types::CONVERTED_BIN {
            format!("CONVERT({operand} USING utf8mb4) COLLATE utf8mb4_bin")
        } else {
            format!("{operand} COLLATE {collation}")
        }
    }

    fn beyond_ascii(&self, operand: &str) -> Option<String> {
        Some(format!("({operand}) REGEXP '[^ -~]'"))
    }
}

/// The `FROM` text of a [`RemoteQuery::union`]: `(SELECT … FROM t1 … UNION ALL SELECT … FROM t2
/// …) AS bicraft_union`, `names` holding each branch's quoted table name.
pub fn union(q: &RemoteQuery, names: &[String]) -> Result<String, String> {
    sql_text::union_all(&mut MySql::of(q), &q.union, names, true)
}

/// The rows of the statement `sql`, whose columns are `columns`, as a table, after `change`
/// ([`RemoteQuery::rows`]); and its columns.
pub fn rows(
    sql: &str,
    columns: &[RemoteColumn],
    change: Option<&Change>,
) -> Result<(String, Vec<RemoteColumn>), String> {
    sql_text::rows(&mut MySql::default(), sql, columns, change, ("ASC", "DESC"))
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
    select_distinct(q, table, columns, joined, None)
}

/// The number of rows of each group of the different rows of a query with one column more than the groups', as the number of
/// different values of that column in each group of the query's own rows; and the column. MySQL and MariaDB write the
/// different rows of a joined table to a temporary table before they count them, and count the values as they
/// read them: over three million sales, the clients of twelve categories took 32 s one way and 4 s the other (MariaDB
/// 10.11, 2026-12-31).
pub fn one_level(q: &RemoteQuery) -> Option<(RemoteQuery, String)> {
    let (g, r) = (q.group.as_ref()?, q.rows.as_ref()?);
    let of = r.query.group.as_ref()?;
    let whole =
        |q: &RemoteQuery| q.having.is_empty() && q.sort.is_empty() && q.limit.is_none() && q.skip == 0;
    let mut more = of.keys.iter().filter(|k| !g.keys.contains(k));
    let (Some(column), None) = (more.next(), more.next()) else {
        return None;
    };
    let counts = !g.aggregates.is_empty() && g.aggregates.iter().all(|a| a.function == AggFn::Rows);
    if r.change.is_some()
        || !counts
        || !of.aggregates.is_empty()
        || !whole(&r.query)
        || !g.keys.iter().all(|k| of.keys.contains(k))
        || !(q.filter.is_empty() && q.joins.is_empty() && q.union.is_empty())
    {
        return None;
    }
    let one = RemoteQuery {
        group: Some(g.clone()),
        having: q.having.clone(),
        sort: q.sort.clone(),
        limit: q.limit,
        skip: q.skip,
        wide_sums: q.wide_sums,
        ..r.query.clone()
    };
    Some((one, column.clone()))
}

/// [`select`], where the rows a group counts are the different values of the column `distinct`, a null one of them
/// ([`one_level`]).
pub fn select_distinct(
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
    distinct: Option<&str>,
) -> Result<String, String> {
    sql_text::select_limit(
        &mut MySql::of(q),
        q,
        table,
        columns,
        joined,
        ("ASC", "DESC"),
        |d, g, from, all| grouped(d, (q, distinct), g, from, all),
    )
}

/// `SELECT keys, aggregates FROM table [WHERE …] GROUP BY keys`: sums of whole numbers are cast
/// to `SIGNED` (MySQL sums integers as `DECIMAL`); without keys, `HAVING COUNT(*) > 0` (no row
/// for no rows, as M). In a row expression, a product with a double among its parts starts from
/// the double `1e0`, so every step is a double; whole numbers are cast to `SIGNED` (an
/// `UNSIGNED` factor would make the product unsigned, failing on a negative) and decimals stay
/// exact ([`bicraft_data::connect::RowExpr::sql`]).
fn grouped(
    d: &mut MySql,
    (q, distinct): (&RemoteQuery, Option<&str>),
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
                // `SUM` of whole numbers is a `DECIMAL`, which the cast would cut to 64 bits
                // without an error
                let narrow = !q.wide_sums && c.ty == RemoteType::Int64;
                if narrow || matches!(c.ty, RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32) {
                    format!("CAST(SUM({}) AS SIGNED)", ident(&c.name))
                } else {
                    format!("SUM({})", ident(&c.name))
                }
            }
            AggFn::Min(c) => format!("MIN({})", d.day(&find_column(columns, c)?.name)),
            AggFn::Max(c) => format!("MAX({})", d.day(&find_column(columns, c)?.name)),
            AggFn::Count(c) => format!("COUNT({})", d.day(&find_column(columns, c)?.name)),
            AggFn::Rows => match distinct {
                Some(c) => {
                    let c = find_column(columns, c)?;
                    let c = match d.is_day(&c.name) {
                        true => d.day(&c.name),
                        false => sql_text::key(d, c),
                    };
                    format!("COUNT(DISTINCT {c}) + MAX({c} IS NULL)")
                }
                None => "COUNT(*)".to_string(),
            },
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
                // whole numbers as `SIGNED` (an `UNSIGNED` one would make a product or a
                // negation unsigned, failing on a negative); a product of doubles starts from `1e0`
                let value = |c: &str, ty: RemoteType, _: RowKind| match ty {
                    RemoteType::Decimal | RemoteType::Double => ident(c),
                    _ => format!("CAST({} AS SIGNED)", ident(c)),
                };
                let real = |x: f64| format!("{x}e0");
                // `CAST(… AS DOUBLE)` needs MySQL 8.0.17: `1e0 *` makes the double
                let units = |e: &str| format!("(1e0 * CAST(({e}) * 10000 AS SIGNED))");
                let whole = |e: &str| format!("CAST({e} AS SIGNED)");
                let text = |t: &str| Ok(text_literal(t));
                let w = RowSql {
                    ident: &ident,
                    value: &value,
                    real: &real,
                    double_product: "1e0 * ",
                    units: &units,
                    whole: &whole,
                    ten_thousandth: "0.0001",
                    function: &|f| f,
                    text: &text,
                    text_column: &|c: &RemoteColumn| sql_text::key(&*d, c),
                    date: &literal,
                    date_column: &|c: &RemoteColumn| d.read(&c.name),
                    nan: "",
                    wide_int: "",
                    wide_decimal: "",
                };
                let e = e.sql(kind, columns, &w)?;
                let e = match f {
                    // in double precision, as M's: AVG of whole numbers or decimals keeps four digits more
                    ListFn::Average => format!("AVG(({e}) + 0e0)"),
                    f => format!("{}({e})", f.sql()),
                };
                if kind == RowKind::Whole && *f == ListFn::Sum {
                    format!("CAST({e} AS SIGNED)")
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

/// The columns of a table, without rows.
pub fn columns(table: &str) -> String {
    format!("SELECT * FROM {table} LIMIT 0")
}

/// The name, character set and collation of each column of the table `schema`.`item` with a
/// collation (text), from `information_schema.COLUMNS`.
pub fn collations(schema: &str, item: &str) -> String {
    format!(
        "SELECT COLUMN_NAME, CHARACTER_SET_NAME, COLLATION_NAME FROM information_schema.COLUMNS \
         WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {} AND COLLATION_NAME IS NOT NULL",
        text_literal(schema),
        text_literal(item)
    )
}

/// The decimal columns of four decimals at most of the table `schema`.`item`, from `information_schema.COLUMNS`.
pub fn cents(schema: &str, item: &str) -> String {
    format!(
        "SELECT COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {} \
         AND DATA_TYPE = 'decimal' AND NUMERIC_SCALE <= 4",
        text_literal(schema),
        text_literal(item)
    )
}

/// The columns of a table that hold no null (a null and the name), then those of each unique index
/// over whole columns (the index's name and the column's), from `information_schema`; nothing for a
/// view.
pub fn table_keys(schema: &str, item: &str) -> String {
    let of = format!(
        "TABLE_SCHEMA = {} AND TABLE_NAME = {}",
        text_literal(schema),
        text_literal(item)
    );
    format!(
        "SELECT NULL AS k, COLUMN_NAME AS c FROM information_schema.COLUMNS WHERE {of} AND IS_NULLABLE = 'NO' \
         AND EXISTS (SELECT 1 FROM information_schema.TABLES WHERE {of} AND TABLE_TYPE = 'BASE TABLE') \
         UNION ALL SELECT INDEX_NAME, COLUMN_NAME FROM information_schema.STATISTICS AS s WHERE {of} \
         AND NON_UNIQUE = 0 AND NOT EXISTS (SELECT 1 FROM information_schema.STATISTICS AS p \
         WHERE p.TABLE_SCHEMA = s.TABLE_SCHEMA AND p.TABLE_NAME = s.TABLE_NAME AND p.INDEX_NAME = s.INDEX_NAME \
         AND (p.SUB_PART IS NOT NULL OR p.COLUMN_NAME IS NULL)) ORDER BY 1, 2"
    )
}

/// The tables and views the user may see in every database but MySQL's own
/// (`ReturnSingleDatabase = false`, the default).
pub const OBJECTS: &str = "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES \
     WHERE TABLE_SCHEMA NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys') ORDER BY 1, 2";

/// The tables and views of the connection's database (`ReturnSingleDatabase = true`).
pub const OBJECTS_ONE: &str = "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES \
     WHERE TABLE_SCHEMA = DATABASE() ORDER BY 1, 2";

/// The foreign keys of every database but MySQL's own, a row per key column in key order: its
/// name, the holding table's database and name, the column, the referenced table's database and
/// name and the referenced column.
pub const FOREIGN_KEYS: &str = "SELECT CONSTRAINT_NAME, TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME, \
     REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME FROM information_schema.KEY_COLUMN_USAGE \
     WHERE REFERENCED_TABLE_NAME IS NOT NULL \
     AND TABLE_SCHEMA NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys') \
     ORDER BY TABLE_SCHEMA, TABLE_NAME, CONSTRAINT_NAME, ORDINAL_POSITION";

/// The foreign keys of the connection's database (`ReturnSingleDatabase = true`), as
/// [`FOREIGN_KEYS`].
pub const FOREIGN_KEYS_ONE: &str = "SELECT CONSTRAINT_NAME, TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME, \
     REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME FROM information_schema.KEY_COLUMN_USAGE \
     WHERE REFERENCED_TABLE_NAME IS NOT NULL AND TABLE_SCHEMA = DATABASE() \
     ORDER BY TABLE_SCHEMA, TABLE_NAME, CONSTRAINT_NAME, ORDINAL_POSITION";

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_data::connect::{Aggregate, Join, JoinKey, JoinKind, JoinRule, Rows, SortKey};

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
            "SELECT `day`, `id` FROM `shop`.`t` WHERE (`id` <> -3 OR `id` IS NULL) AND TO_DAYS(`day`) >= 366 \
             AND (`day` >= DATE '2026-01-02' AND TO_DAYS(`day`) >= 366) AND `na``me` IN (_utf8mb4 X'4F27425CC3A9', TRUE) \
             ORDER BY CASE WHEN TO_DAYS(`day`) >= 366 THEN `day` END DESC, `id` ASC LIMIT 10"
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

    /// The different values of a column, by group, are counted in one pass over the rows, a null one of them; the different
    /// combinations of two columns by their groups.
    #[test]
    fn different_values_are_counted_in_one_level() {
        let grouping = |keys: &[&str], aggregates: Vec<Aggregate>| Grouping {
            keys: keys.iter().map(|k| k.to_string()).collect(),
            aggregates,
        };
        let count = Aggregate {
            name: "n".into(),
            function: AggFn::Rows,
        };
        let q = |of: &[&str]| RemoteQuery {
            rows: Some(Box::new(Rows {
                query: RemoteQuery {
                    table: vec!["shop.t".into()],
                    filter: vec![Pred::NotNull("id".into())],
                    group: Some(grouping(of, Vec::new())),
                    ..Default::default()
                },
                change: None,
            })),
            group: Some(grouping(&["id"], vec![count.clone()])),
            ..Default::default()
        };
        let (one, column) = one_level(&q(&["day", "id"])).unwrap();
        assert_eq!(
            select_distinct(&one, "t", &cols(), &[], Some(&column)).unwrap(),
            "SELECT `id`, COUNT(DISTINCT CASE WHEN TO_DAYS(`day`) >= 366 THEN `day` END) + \
             MAX(CASE WHEN TO_DAYS(`day`) >= 366 THEN `day` END IS NULL) AS `n` \
             FROM t WHERE `id` IS NOT NULL GROUP BY `id`"
        );
        assert!(one_level(&q(&["day", "na`me", "id"])).is_none());
        assert!(one_level(&q(&["id"])).is_none());
    }

    /// A text in any case, whatever is beyond ASCII with it, and the rows a condition does not keep.
    #[test]
    fn texts_in_any_case_and_contraries() {
        let p = Pred::Not(Box::new(Pred::AnyCase {
            column: "c".into(),
            values: vec!["O'Neil".into()],
            collation: Some("utf8mb4_bin"),
        }));
        assert_eq!(
            sql_text::predicate(&mut MySql::default(), &p).unwrap(),
            "CASE WHEN (UPPER(RTRIM(`c` COLLATE utf8mb4_bin)) COLLATE utf8mb4_bin IN (_utf8mb4 X'4F274E45494C') \
             OR (`c` COLLATE utf8mb4_bin) REGEXP '[^ -~]') THEN 0 ELSE 1 END = 1"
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
        let sql = sql_text::predicate(&mut MySql::default(), &among).unwrap();
        assert_eq!(
            sql,
            "`k` IN (SELECT `id` FROM T WHERE `id` IS NOT NULL AND `w` >= 2.5e0)"
        );
        let sql = sql_text::predicate(&mut MySql::default(), &at("a", fraction("2.5", false))).unwrap();
        assert_eq!(sql, "`a` >= 2.5");
        let sql = sql_text::predicate(&mut MySql::default(), &at("m", moment)).unwrap();
        assert_eq!(sql, "`m` >= TIMESTAMP '2024-02-29 12:34:56.007'");
    }

    /// A zero date is null for M: it counts for nothing, is no minimum and passes no condition a null
    /// does not.
    #[test]
    fn a_zero_date_is_no_date() {
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        let mut q = RemoteQuery {
            filter: vec![Pred::Or(vec![
                Pred::IsNull("day".into()),
                Pred::Compare {
                    column: "day".into(),
                    op: CmpOp::Lt,
                    value: Literal::Date {
                        year: 2026,
                        month: 1,
                        day: 2,
                    },
                },
            ])],
            group: Some(Grouping {
                keys: vec!["day".into()],
                aggregates: vec![agg("n", AggFn::Count("day".into()))],
            }),
            wide_sums: true,
            ..Default::default()
        };
        let kept = "COUNT(CASE WHEN TO_DAYS(`day`) >= 366 THEN `day` END) AS `n` FROM t WHERE \
             (COALESCE(TO_DAYS(`day`), 0) < 366 OR (`day` < DATE '2026-01-02' AND TO_DAYS(`day`) >= 366)) GROUP BY";
        assert_eq!(
            select(&q, "t", &cols(), &[]).unwrap(),
            format!(
                "SELECT CASE WHEN TO_DAYS(`day`) >= 366 THEN `day` END AS `day`, {kept} CASE WHEN TO_DAYS(`day`) \
                 >= 366 THEN `day` END"
            )
        );
        // (a visual adds its blank groups up)
        q.wide_sums = false;
        assert_eq!(
            select(&q, "t", &cols(), &[]).unwrap(),
            format!("SELECT `day`, {kept} `day`")
        );
    }

    /// M adds whole numbers as doubles: a sum past 64 bits is not cut to them, as the cast does
    /// without an error, and a product does not overflow.
    #[test]
    fn wide_sums_are_not_cut_to_64_bits() {
        use bicraft_data::connect::RowExpr;
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        let square = RowExpr::Mul(
            Box::new(RowExpr::Column("big".into())),
            Box::new(RowExpr::Column("big".into())),
        );
        let q = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: vec![
                    agg("s", AggFn::Sum("big".into())),
                    agg("i", AggFn::Sum("id".into())),
                    agg("p", AggFn::Row(ListFn::Sum, square)),
                ],
            }),
            wide_sums: true,
            ..Default::default()
        };
        assert_eq!(
            select(&q, "t", &cols(), &[]).unwrap(),
            "SELECT SUM(`big`) AS `s`, CAST(SUM(`id`) AS SIGNED) AS `i`, SUM(1e0 * CAST(`big` AS SIGNED) * \
             CAST(`big` AS SIGNED)) AS `p` FROM t HAVING COUNT(*) > 0"
        );
    }

    /// M's average is a double: MySQL's own of whole numbers would keep four decimals.
    #[test]
    fn an_average_is_made_in_double_precision() {
        let q = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: vec![Aggregate {
                    name: "a".into(),
                    function: AggFn::Row(
                        ListFn::Average,
                        bicraft_data::connect::RowExpr::Column("big".into()),
                    ),
                }],
            }),
            ..Default::default()
        };
        let sql = select(&q, "t", &cols(), &[]).unwrap();
        assert!(sql.contains("AVG(") && sql.contains("+ 0e0)"), "{sql}");
    }

    /// Two nulls match, each kind of join is written, and the rows of a query are read as a table.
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
            "SELECT `id`, `cname` FROM t RIGHT JOIN (SELECT `cid` AS `k`, `name` AS `cname` FROM c) AS `bicraft_join0` ON `id` <=> `k`"
        );
        assert_eq!(
            sql(&joined(JoinKind::Anti, vec![])),
            "SELECT `id` FROM t WHERE NOT EXISTS (SELECT 1 FROM (SELECT `cid` AS `k` FROM c) AS `bicraft_join0` WHERE `id` <=> `k`)"
        );
        let change = Change::Unpivot {
            columns: vec!["id".into(), "big".into()],
            attribute: "a".into(),
            value: "v".into(),
        };
        let (text, columns) = rows("SELECT 1", &cols(), Some(&change)).unwrap();
        assert!(
            text.contains(
                "CASE `bicraft_names`.`bicraft_at` WHEN 0 THEN `id` WHEN 1 THEN `big` END IS NOT NULL"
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
                    collation: None,
                    upper: None,
                }],
                columns: vec![("name".into(), "cname".into())],
            }],
            ..Default::default()
        };
        let c = vec![col("cid", RemoteType::Int32), col("name", RemoteType::Text)];
        assert_eq!(
            select(&q, "`shop`.`t`", &cols(), &[("`shop`.`c`".into(), c)]).unwrap(),
            "SELECT `cname`, CAST(SUM(`big`) AS SIGNED) AS `s`, MIN(CASE WHEN TO_DAYS(`day`) >= 366 THEN `day` END) AS `lo`, COUNT(`id`) AS `n`, \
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

    /// The groups filtered, sorted and cut around the grouping's statement, and a joined table cut.
    #[test]
    fn groups_are_filtered_sorted_and_cut() {
        let q = RemoteQuery {
            group: Some(Grouping {
                keys: vec!["name".into()],
                aggregates: vec![Aggregate {
                    name: "s".into(),
                    function: AggFn::Sum("big".into()),
                }],
            }),
            joins: vec![Join {
                table: vec!["shop.c".into()],
                filter: vec![Pred::NotNull("cid".into())],
                keys: vec![JoinKey {
                    left: "id".into(),
                    right: "cid".into(),
                    alias: "bicraft_join0_key0".into(),
                    collation: None,
                    upper: None,
                }],
                columns: vec![("name".into(), "name".into())],
            }],
            join_limits: vec![(0, 9)],
            having: vec![Pred::Compare {
                column: "s".into(),
                op: CmpOp::Ge,
                value: Literal::Int(5),
            }],
            sort: vec![SortKey {
                column: "s".into(),
                descending: true,
            }],
            limit: Some(3),
            ..Default::default()
        };
        let c = vec![col("cid", RemoteType::Int32), col("name", RemoteType::Text)];
        assert_eq!(
            select(&q, "t", &cols(), &[("c".into(), c)]).unwrap(),
            "SELECT `name`, `s` FROM (SELECT `name`, CAST(SUM(`big`) AS SIGNED) AS `s` FROM t LEFT JOIN \
             (SELECT `cid` AS `bicraft_join0_key0`, `name` AS `name` FROM c WHERE `cid` IS NOT NULL LIMIT 9) \
             AS `bicraft_join0` ON `id` = `bicraft_join0_key0` GROUP BY `name`) AS `bicraft_groups` \
             WHERE `s` >= 5 ORDER BY `s` DESC LIMIT 3"
        );
    }
}
