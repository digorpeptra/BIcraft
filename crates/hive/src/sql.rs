//! The SQL the Spark and Impala connectors send for the queries the evaluator folds
//! ([`RemoteQuery`]), written only with the constructs the Spark SQL, HiveQL and Impala SQL
//! references document alike: backtick identifiers (a backtick doubled), `'…'` literals with
//! backslash escapes, `DATE 'yyyy-mm-dd'`, `TRUE`/`FALSE`, `LIMIT n`, `ORDER BY … NULLS
//! FIRST`/`NULLS LAST`, left joins of subqueries and `GROUP BY` with `SUM`, `MIN`, `MAX` and
//! `COUNT`. They compare texts by their bytes, as M does, but for a `CHAR`, and for a column of Spark with a
//! collation ([`plain_texts`]). See docs/formats/hiveserver2.md.
//!
//! Role: write sql

#[cfg(test)]
use bicraft_data::connect::Pred;
use bicraft_data::connect::{
    AggFn, CmpOp, Grouping, ListFn, Literal, RemoteColumn, RemoteQuery, RemoteType, RemoteValue, RowKind,
    RowSql,
};
use bicraft_data::sql_text::{self, Dialect, find_column, one_zero};

use crate::Flavor;

/// `` `name` ``.
pub fn ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// `` `a`.`b` ``.
pub fn path(names: &[&str]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

/// `'text'`, with `\` and `'` escaped by a backslash (the three engines read backslash escapes
/// in string literals).
pub fn text_literal(t: &str) -> Result<String, String> {
    if t.contains('\0') {
        return Err("a text constant cannot hold a NUL character".into());
    }
    Ok(format!("'{}'", t.replace('\\', "\\\\").replace('\'', "\\'")))
}

fn literal(v: &Literal) -> Result<String, String> {
    Ok(match v {
        Literal::Logical(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Literal::Int(n) => n.to_string(),
        Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) | Literal::Fraction { .. } => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
        Literal::Text(t) => text_literal(t)?,
        Literal::Date { year, month, day } => {
            if !(1..=9999).contains(year) {
                return Err(format!("the year {year} is outside the dates of the source"));
            }
            format!("DATE '{year:04}-{month:02}-{day:02}'")
        }
    })
}

/// The dialect of [`sql_text`].
struct Hive {
    flavor: Flavor,
    /// The columns in scope that hold doubles.
    doubles: Vec<String>,
    /// Those that hold texts.
    texts: Vec<String>,
}

/// The text `operand` as it is for Spark, which compares a `CHAR` with a shorter constant, or a shorter `CHAR`, as if that
/// one were filled with spaces, and does not say which columns are one.
fn as_it_is(operand: &str) -> String {
    format!("concat({operand}, '')")
}

impl Hive {
    fn double(&self, column: &str) -> bool {
        self.doubles.iter().any(|c| c == column)
    }

    /// Whether `column` may be a `CHAR` of Spark ([`as_it_is`]).
    fn padded(&self, column: &str) -> bool {
        self.flavor == Flavor::Spark && self.texts.iter().any(|c| c == column)
    }

    /// Whether `column` holds a double of Hive, whose `-0.0` is not `0.0` for a sort or a group, and whose extremes pass a `NaN` over or keep it by the way they are computed
    /// (4.2.1, observed on 2026-12-31). Spark takes the two zeros for one, and `NaN` for the largest.
    fn odd(&self, column: &str) -> bool {
        matches!(self.flavor, Flavor::HiveLlap | Flavor::AzureHiveLlap) && self.double(column)
    }

    /// Whether the extremes of the double `column` are written so that they take `NaN` as M does.
    fn extremes(&self, column: &str) -> bool {
        self.flavor != Flavor::Spark && self.double(column)
    }

    /// Whether the double `column` is no number.
    fn no_number(&self, column: &str) -> String {
        let c = ident(column);
        match self.flavor {
            Flavor::Spark => format!("isnan({c})"),
            Flavor::Impala => format!("is_nan({c})"),
            // (it has no function for it)
            Flavor::HiveLlap | Flavor::AzureHiveLlap => format!("CAST({c} AS STRING) = 'NaN'"),
        }
    }
}

impl Dialect for Hive {
    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        literal(v)
    }

    fn never(&self) -> &'static str {
        "1 = 0"
    }

    fn scope(&mut self, columns: &[RemoteColumn]) {
        self.doubles = sql_text::doubles(columns);
        let texts = columns.iter().filter(|c| c.ty == RemoteType::Text);
        self.texts = texts.map(|c| c.name.clone()).collect();
    }

    /// Hive refuses to compare a `BIGINT` with a `DOUBLE` (4.2.1, `hive.strict.checks.type.safety`, on by
    /// default; observed on 2026-12-31): a whole constant past an `INT` is a `DOUBLE` beside one, as M compares.
    fn compared(&mut self, column: &str, v: &Literal) -> Result<String, String> {
        match v {
            Literal::Int(n) if i32::try_from(*n).is_err() && self.double(column) => {
                Ok(format!("CAST({n} AS DOUBLE)"))
            }
            v => literal(v),
        }
    }

    /// A comparison with 0 reads one zero: Spark 4.3.0 and Hive 4.2.1 skip the parts of a Parquet file whose
    /// only zero is `-0.0` (observed on 2026-12-31).
    fn operand(&self, column: &str, value: &Literal) -> String {
        match value {
            Literal::Int(0) if self.double(column) => one_zero(&ident(column)),
            _ => ident(column),
        }
    }

    /// (The bare comparison beside the exact one is what the source skips parts of its files by.)
    fn equal(&self, column: &str, operand: &str, constant: &str) -> String {
        if self.padded(column) {
            format!("({operand} = {constant} AND {} = {constant})", as_it_is(operand))
        } else {
            format!("{operand} = {constant}")
        }
    }

    fn unlike(&self, column: &str, operand: &str) -> String {
        if self.padded(column) {
            as_it_is(operand)
        } else {
            operand.to_string()
        }
    }

    fn joined_key(&self, key: String, ty: RemoteType) -> String {
        match (self.flavor, ty) {
            (Flavor::Spark, RemoteType::Text) => as_it_is(&key),
            // (Hive joins no `-0.0` with a `0.0`: 4.2.1, observed on 2027-01-01)
            (Flavor::HiveLlap | Flavor::AzureHiveLlap, RemoteType::Double) => one_zero(&key),
            _ => key,
        }
    }

    fn one_of(&self, column: &str, operand: &str, constants: &[String]) -> String {
        let zero = self.double(column) && constants.iter().any(|c| c == "0");
        let operand = if zero {
            one_zero(&ident(column))
        } else {
            operand.to_string()
        };
        let list = constants.join(", ");
        if self.padded(column) {
            format!("({operand} IN ({list}) AND {} IN ({list}))", as_it_is(&operand))
        } else {
            format!("{operand} IN ({list})")
        }
    }

    /// `NaN` is over every number there (observed on Spark 4.3.0 and Hive 4.2.1), and over none for M.
    fn ordered(&self, column: &str, op: CmpOp, comparison: String) -> String {
        if self.double(column) {
            sql_text::over_numbers(op, comparison, || format!("NOT {}", self.no_number(column)))
        } else {
            comparison
        }
    }

    fn grouped_as(&self, column: &str) -> Option<String> {
        self.odd(column).then(|| one_zero(&ident(column)))
    }

    fn sort_key(&self, column: &str, _descending: bool, word: &str) -> String {
        if self.odd(column) {
            format!("{} {word}", one_zero(&ident(column)))
        } else if self.flavor == Flavor::Impala && self.double(column) {
            // (Impala 4.5.3 puts `NaN` before every number)
            format!("{} {word}, {} {word}", self.no_number(column), ident(column))
        } else {
            format!("{} {word}", ident(column))
        }
    }
}

/// `SELECT … FROM table [LEFT JOIN …] [WHERE …] [ORDER BY …] [LIMIT n]` over `table` (a quoted
/// name) whose columns are `columns`; `joined` holds each joined table's quoted name and
/// columns, in the order of [`RemoteQuery::joins`]. A limit of no rows reads none (an outer
/// `WHERE 1 = 0`, so the columns stay).
pub fn select(
    flavor: Flavor,
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
) -> Result<String, String> {
    let mut unlimited = q.clone();
    unlimited.limit = None;
    let sql = sql_text::select_limit(
        &mut Hive {
            flavor,
            doubles: Vec::new(),
            texts: Vec::new(),
        },
        &unlimited,
        table,
        columns,
        joined,
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |d, g, from, all| grouped(d, q, g, from, all),
    )?;
    Ok(match q.limit {
        Some(0) => format!("SELECT * FROM ({sql}) AS `bicraft_none` WHERE 1 = 0"),
        // (the groups without a condition or a sort are cut where they are made)
        Some(n) => format!("{sql} LIMIT {n}"),
        None => sql,
    })
}

/// `SELECT keys, aggregates FROM table [WHERE …] GROUP BY keys`: sums of `TINYINT`, `SMALLINT`
/// and `INT` columns are taken as `BIGINT`; without keys, `HAVING COUNT(*) > 0` (no row for no
/// rows, as M). A row expression computes in `BIGINT`, in `DOUBLE` when a double is among its
/// parts, or in exact decimals; those of M's own sums never in `BIGINT` ([`RemoteQuery::wide_sums`]).
fn grouped(
    d: &mut Hive,
    q: &RemoteQuery,
    g: &Grouping,
    table: &str,
    columns: &[RemoteColumn],
) -> Result<String, String> {
    let mut items: Vec<String> = Vec::new();
    for k in &g.keys {
        let c = ident(&find_column(columns, k)?.name);
        items.push(match d.grouped_as(k) {
            Some(e) => format!("{e} AS {c}"),
            None => c,
        });
    }
    for a in &g.aggregates {
        let e = match &a.function {
            AggFn::Sum(c) => {
                let c = find_column(columns, c)?;
                if matches!(c.ty, RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32) {
                    format!("SUM(CAST({} AS BIGINT))", ident(&c.name))
                } else if q.wide_sums && c.ty == RemoteType::Int64 {
                    // (a sum of `BIGINT` past one is an error of Spark, and another number of Hive and Impala)
                    format!("SUM(CAST({} AS DECIMAL(38, 0)))", ident(&c.name))
                } else {
                    format!("SUM({})", ident(&c.name))
                }
            }
            // (the smallest of the numbers, or `NaN` without any)
            AggFn::Min(c) if d.extremes(c) => {
                let x = ident(c);
                format!(
                    "COALESCE(MIN(CASE WHEN {} THEN NULL ELSE {x} END), MIN({x}))",
                    d.no_number(c)
                )
            }
            // (`NaN` is the largest)
            AggFn::Max(c) if d.extremes(c) => format!(
                "CASE WHEN MAX(CASE WHEN {} THEN 1 ELSE 0 END) = 1 THEN CAST('NaN' AS DOUBLE) ELSE MAX({}) END",
                d.no_number(c),
                ident(c)
            ),
            AggFn::Min(c) => format!("MIN({})", ident(&find_column(columns, c)?.name)),
            AggFn::Max(c) => format!("MAX({})", ident(&find_column(columns, c)?.name)),
            AggFn::Count(c) => format!("COUNT({})", ident(&find_column(columns, c)?.name)),
            AggFn::Rows => "COUNT(*)".to_string(),
            AggFn::Row(f, e) => {
                let kind = e
                    .kind(&|c| columns.iter().find(|x| x.name == c).map(|x| x.ty))
                    .ok_or("a row expression the source would not compute as the model does")?;
                // M computes whole numbers as doubles, which overflow nothing
                let kind = match kind {
                    RowKind::Whole if q.wide_sums => RowKind::Double,
                    kind => kind,
                };
                let value = |c: &str, ty: RemoteType, kind: RowKind| match (kind, ty) {
                    (RowKind::Double, _) => format!("CAST({} AS DOUBLE)", ident(c)),
                    (_, RemoteType::Decimal) => ident(c),
                    _ => format!("CAST({} AS BIGINT)", ident(c)),
                };
                let real = |x: f64| format!("CAST({x:e} AS DOUBLE)");
                let int = |n: i64| format!("CAST({n} AS BIGINT)");
                let units = |e: &str| {
                    format!("CAST(CAST(CAST(({e}) AS DECIMAL(31, 4)) * 10000 AS BIGINT) AS DOUBLE)")
                };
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
                    text: &text_literal,
                    text_column: &|c: &RemoteColumn| d.unlike(&c.name, &ident(&c.name)),
                    date: &literal,
                    date_column: &|c: &RemoteColumn| ident(&c.name),
                    nan: "",
                    wide_int: "",
                    wide_decimal: "",
                };
                let e = format!("{}({})", f.sql(), e.sql_typed(kind, columns, &w, &int)?);
                if kind == RowKind::Whole && *f == ListFn::Sum {
                    format!("CAST({e} AS BIGINT)")
                } else {
                    e
                }
            }
        };
        items.push(format!("{e} AS {}", ident(&a.name)));
    }
    sql_text::grouped(d, q, &g.keys, columns, table, items, "COUNT(*)")
}

/// The names a statement of `q` gives to columns of its answer: the joined tables' and the aggregates', in the
/// order they are selected, after the columns that keep their own.
pub fn given(q: &RemoteQuery) -> Vec<&str> {
    let joined = q.joins.iter().flat_map(|j| &j.columns).map(|(_, n)| n.as_str());
    let groups = q.group.iter().flat_map(|g| &g.aggregates);
    joined.chain(groups.map(|a| a.name.as_str())).collect()
}

/// Hive answers the names a statement gives in lower case (4.2.1, observed on 2026-12-31): `columns` have
/// again those of [`given`].
pub fn rename(columns: &mut [RemoteColumn], given: &[&str]) {
    let mut left: Vec<&str> = given.to_vec();
    // (from the end: a column of the table may have the same name but for its case)
    for c in columns.iter_mut().rev() {
        let same = |g: &&str| **g == c.name || g.to_lowercase() == c.name;
        if let Some(i) = left.iter().rposition(same) {
            c.name = left.remove(i).to_string();
        }
    }
}

/// The statement whose answer gives a table's columns, without rows.
pub fn columns(table: &str) -> String {
    format!("SELECT * FROM {table} LIMIT 0")
}

/// The statement by which Spark (3.0 and later) says the types of a table's columns as they are written: `string`, or
/// `string collate UNICODE_CI`, which the description of an answer does not tell apart.
pub fn types(table: &str) -> String {
    format!("DESCRIBE QUERY SELECT * FROM {table}")
}

/// The names of the columns that `rows`, the answer to [`types`], says are texts compared by their bytes.
pub fn plain_texts(rows: &[Vec<RemoteValue>]) -> Vec<&str> {
    rows.iter()
        .filter_map(|row| match row.as_slice() {
            [RemoteValue::Text(name), RemoteValue::Text(ty), ..] if ty == "string" => Some(name.as_str()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_data::connect::{Aggregate, Join, JoinKey, RowExpr, SortKey};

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

    /// What real servers answered otherwise than M over the same rows (2026-12-31): `NaN` over every number,
    /// and on Hive two zeros and extremes that pass `NaN` over.
    #[test]
    fn doubles_compare_sort_and_group_as_m_does() {
        let columns = [col("n", RemoteType::Int32), col("x", RemoteType::Double)];
        let over = |column: &str, n: i64| RemoteQuery {
            table: vec!["t".into()],
            filter: vec![Pred::Compare {
                column: column.into(),
                op: CmpOp::Gt,
                value: Literal::Int(n),
            }],
            ..Default::default()
        };
        let write = |f: Flavor, q: &RemoteQuery| select(f, q, "`t`", &columns, &[]).unwrap();
        assert!(write(Flavor::Spark, &over("x", 5)).ends_with("WHERE (`x` > 5 AND NOT isnan(`x`))"));
        assert!(write(Flavor::Impala, &over("x", 5)).ends_with("WHERE (`x` > 5 AND NOT is_nan(`x`))"));
        assert!(write(Flavor::HiveLlap, &over("n", 0)).ends_with("WHERE `n` > 0"));
        let zero = "CASE WHEN ABS(`x`) = 0 THEN CAST(0 AS DOUBLE) ELSE `x` END";
        assert!(
            write(Flavor::HiveLlap, &over("x", 0))
                .ends_with(&format!("WHERE ({zero} > 0 AND NOT CAST(`x` AS STRING) = 'NaN')"))
        );
        let mut q = over("n", 1);
        q.filter.clear();
        q.group = Some(Grouping {
            keys: vec!["x".into()],
            aggregates: vec![Aggregate {
                name: "hi".into(),
                function: AggFn::Max("x".into()),
            }],
        });
        assert_eq!(
            write(Flavor::Spark, &q),
            "SELECT `x`, MAX(`x`) AS `hi` FROM `t` GROUP BY `x`"
        );
        let hive = write(Flavor::HiveLlap, &q);
        assert!(
            hive.starts_with(&format!("SELECT {zero} AS `x`, CASE WHEN MAX(CASE")),
            "{hive}"
        );
        assert!(hive.ends_with(&format!("GROUP BY {zero}")), "{hive}");
    }

    /// A sum that M makes past 64 bits is a number, where Spark fails and the others give another one.
    #[test]
    fn wide_sums_are_not_cut_to_64_bits() {
        let product = RowExpr::Mul(
            Box::new(RowExpr::Column("n".into())),
            Box::new(RowExpr::Column("n".into())),
        );
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        let mut q = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: vec![
                    agg("s", AggFn::Sum("n".into())),
                    agg("p", AggFn::Row(ListFn::Sum, product)),
                ],
            }),
            wide_sums: true,
            ..Default::default()
        };
        let sql =
            |q: &RemoteQuery| select(Flavor::Spark, q, "t", &[col("n", RemoteType::Int64)], &[]).unwrap();
        let wide = sql(&q);
        assert!(wide.contains("SUM(CAST(`n` AS DECIMAL(38, 0)))"), "{wide}");
        assert!(
            wide.contains("SUM(CAST(`n` AS DOUBLE) * CAST(`n` AS DOUBLE))"),
            "{wide}"
        );
        q.wide_sums = false;
        assert!(sql(&q).starts_with("SELECT SUM(`n`) AS `s`, CAST(SUM(CAST(`n` AS BIGINT) *"));
    }

    /// Hive compares no `BIGINT` with a `DOUBLE`.
    #[test]
    fn a_large_whole_constant_beside_a_double_is_one() {
        let filter = |column: &str| RemoteQuery {
            table: vec!["t".into()],
            filter: vec![Pred::Compare {
                column: column.into(),
                op: CmpOp::Ge,
                value: Literal::Int(8_999_999_999_999_999),
            }],
            ..Default::default()
        };
        let columns = [col("big", RemoteType::Int64), col("x", RemoteType::Double)];
        for (column, constant) in [
            ("big", "8999999999999999"),
            ("x", "CAST(8999999999999999 AS DOUBLE)"),
        ] {
            let sql = select(Flavor::Spark, &filter(column), "`t`", &columns, &[]).unwrap();
            assert!(sql.contains(&format!("`{column}` >= {constant}")), "{sql}");
        }
    }

    #[test]
    fn selects_fold_filters_sorts_and_limits() {
        let q = RemoteQuery {
            table: vec!["s.t".into()],
            columns: Some(vec!["day".into(), "id".into()]),
            filter: vec![
                Pred::Compare {
                    column: "id".into(),
                    op: CmpOp::Ne,
                    value: Literal::Int(-3),
                },
                Pred::Compare {
                    column: "day".into(),
                    op: CmpOp::Ge,
                    value: Literal::Date {
                        year: 2026,
                        month: 1,
                        day: 2,
                    },
                },
                Pred::In {
                    column: "na`me".into(),
                    values: vec![Literal::Text("O'B\\".into())],
                },
            ],
            sort: vec![SortKey {
                column: "day".into(),
                descending: true,
            }],
            limit: Some(10),
            ..Default::default()
        };
        assert_eq!(
            select(Flavor::Spark, &q, "`s`.`t`", &cols(), &[]).unwrap(),
            "SELECT `day`, `id` FROM `s`.`t` WHERE (`id` <> -3 OR `id` IS NULL) AND `day` >= DATE '2026-01-02' \
             AND (`na``me` IN ('O\\'B\\\\') AND concat(`na``me`, '') IN ('O\\'B\\\\')) ORDER BY `day` DESC NULLS LAST LIMIT 10"
        );
        let none = RemoteQuery {
            limit: Some(0),
            ..Default::default()
        };
        assert_eq!(
            select(Flavor::Spark, &none, "t", &cols(), &[]).unwrap(),
            "SELECT * FROM (SELECT `id`, `na``me`, `day`, `big` FROM t) AS `bicraft_none` WHERE 1 = 0"
        );
        assert!(text_literal("a\0").is_err());
        assert!(
            literal(&Literal::Date {
                year: 0,
                month: 1,
                day: 1
            })
            .is_err()
        );
        assert_eq!(path(&["a", "b`"]), "`a`.`b```");
        assert_eq!(columns("`a`"), "SELECT * FROM `a` LIMIT 0");
    }

    #[test]
    fn groups_and_joins() {
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        let q = RemoteQuery {
            group: Some(Grouping {
                keys: vec!["cname".into()],
                aggregates: vec![
                    agg("s", AggFn::Sum("id".into())),
                    agg("b", AggFn::Sum("big".into())),
                    agg("r", AggFn::Rows),
                ],
            }),
            joins: vec![Join {
                table: vec!["s.c".into()],
                filter: vec![],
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
            select(Flavor::Spark, &q, "`s`.`t`", &cols(), &[("`s`.`c`".into(), c)]).unwrap(),
            "SELECT `cname`, SUM(CAST(`id` AS BIGINT)) AS `s`, SUM(`big`) AS `b`, COUNT(*) AS `r` FROM `s`.`t` \
             LEFT JOIN (SELECT `cid` AS `bicraft_join0_key0`, `name` AS `cname` FROM `s`.`c`) AS `bicraft_join0` \
             ON `id` = `bicraft_join0_key0` GROUP BY `cname`"
        );
    }

    /// The groups are filtered, sorted and cut where they are made: a sum of doubles that is no number passes no
    /// "more than", as in M.
    #[test]
    fn groups_are_filtered_and_cut_at_the_source() {
        let columns = [col("city", RemoteType::Text), col("x", RemoteType::Double)];
        let q = RemoteQuery {
            group: Some(Grouping {
                keys: vec!["city".into()],
                aggregates: vec![Aggregate {
                    name: "s".into(),
                    function: AggFn::Sum("x".into()),
                }],
            }),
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
        for (flavor, number) in [
            (Flavor::Spark, "NOT isnan(`s`)"),
            (Flavor::Impala, "NOT is_nan(`s`)"),
            (Flavor::HiveLlap, "NOT CAST(`s` AS STRING) = 'NaN'"),
        ] {
            let sql = select(flavor, &q, "t", &columns, &[]).unwrap();
            let (groups, after) = sql.split_once(") AS `bicraft_groups`").unwrap();
            assert!(groups.ends_with("GROUP BY `city`"), "{sql}");
            assert!(
                after.starts_with(&format!(" WHERE (`s` >= 5 AND {number}) ORDER BY ")),
                "{sql}"
            );
            assert!(after.ends_with(" LIMIT 3") && after.contains("DESC"), "{sql}");
            assert_eq!(sql.matches("LIMIT").count(), 1, "{sql}");
        }
    }
}
