//! Oracle SQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation (Oracle
//! Database SQL Language Reference: identifiers, literals, the row limiting clause
//! `FETCH FIRST n ROWS ONLY` of 12c, `ORDER BY … NULLS FIRST`; Database Reference: the views
//! `ALL_TABLES`, `ALL_VIEWS` and `ALL_USERS`).
//!
//! Identifiers are double-quoted (`"` doubled inside), so they keep their case. A folded filter
//! compares with numbers and dates (`DATE 'yyyy-mm-dd'`); a text literal is `'…'` with `'`
//! doubled, and an empty text is refused (Oracle reads `''` as `NULL`). Oracle SQL has no logical
//! literal before 23ai, so a comparison with `true` or `false` does not fold. A row limit is
//! `FETCH FIRST n ROWS ONLY`. Sorts write `NULLS FIRST` ascending and `NULLS LAST` descending,
//! M's order. Groupings and joins do not fold yet (table aliases take no `AS` in Oracle).
//!
//! Role: write sql

use bicraft_data::connect::{CmpOp, Literal, RemoteColumn, RemoteQuery, RemoteType};
use bicraft_data::sql_text::{self, Dialect};

/// `"name"`.
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `"a"."b"`.
pub fn path(names: &[&str]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

/// `'text'`.
pub fn text_literal(t: &str) -> Result<String, String> {
    if t.contains('\0') {
        return Err("an Oracle text constant cannot hold a NUL character".into());
    }
    if t.is_empty() {
        return Err("Oracle reads an empty text as null, so a comparison with \"\" does not fold".into());
    }
    Ok(format!("'{}'", t.replace('\'', "''")))
}

fn literal(v: &Literal) -> Result<String, String> {
    Ok(match v {
        Literal::Logical(_) => return Err("Oracle SQL has no logical constant before 23ai".into()),
        Literal::Int(n) => n.to_string(),
        Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) | Literal::Fraction { .. } => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
        Literal::Text(t) => text_literal(t)?,
        Literal::Date { year, month, day } => {
            if !(1..=9999).contains(year) {
                return Err(format!("the year {year} is outside Oracle's dates"));
            }
            format!("DATE '{year:04}-{month:02}-{day:02}'")
        }
    })
}

/// The dialect of [`sql_text`].
#[derive(Default)]
struct Oracle {
    /// The columns that may hold `NaN` (`BINARY_DOUBLE`).
    may_be_nan: Vec<String>,
}

impl Dialect for Oracle {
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
        let may = |c: &&RemoteColumn| c.ty == RemoteType::Double;
        self.may_be_nan = columns.iter().filter(may).map(|c| c.name.clone()).collect();
    }

    /// `NaN` is greater than every number there ("Data Type Comparison Rules", *Numeric Values*), and than none for M.
    fn ordered(&self, column: &str, op: CmpOp, comparison: String) -> String {
        if matches!(op, CmpOp::Gt | CmpOp::Ge) && self.may_be_nan.iter().any(|c| c == column) {
            format!("({comparison} AND {} IS NOT NAN)", ident(column))
        } else {
            comparison
        }
    }
}

/// `SELECT … FROM table [WHERE …] [ORDER BY …] [FETCH FIRST n ROWS ONLY]` over `table` (a quoted
/// name) whose columns are `columns`. A limit of no rows reads none (an outer `WHERE 1 = 0`, so the
/// columns stay).
pub fn select(q: &RemoteQuery, table: &str, columns: &[RemoteColumn]) -> Result<String, String> {
    if q.group.is_some() || !q.joins.is_empty() {
        return Err("the Oracle connector does not fold groupings or joins yet".into());
    }
    let mut unlimited = q.clone();
    unlimited.limit = None;
    let sql = sql_text::select_limit(
        &mut Oracle::default(),
        &unlimited,
        table,
        columns,
        &[],
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |_, _, _, _| Err("the Oracle connector does not fold groupings yet".into()),
    )?;
    Ok(match q.limit {
        Some(0) => format!("SELECT * FROM ({sql}) \"bicraft_none\" WHERE 1 = 0"),
        Some(n) => format!("{sql} FETCH FIRST {n} ROWS ONLY"),
        None => sql,
    })
}

/// The statement whose answer gives a table's columns, without rows.
pub fn columns(table: &str) -> String {
    format!("SELECT * FROM {table} WHERE 1 = 0")
}

/// The owners Oracle maintains (`SYS`, `SYSTEM`, …), left out of navigation.
const USER_SCHEMAS: &str = "OWNER IN (SELECT USERNAME FROM ALL_USERS WHERE ORACLE_MAINTAINED = 'N')";

/// The tables (not dropped, nested or secondary) and views the user may read, outside the
/// schemas Oracle maintains: schema, name and `TABLE` or `VIEW`.
pub fn objects() -> String {
    format!(
        "SELECT OWNER, TABLE_NAME, 'TABLE' FROM ALL_TABLES WHERE DROPPED = 'NO' AND NESTED = 'NO' \
         AND SECONDARY = 'N' AND {USER_SCHEMAS} \
         UNION ALL SELECT OWNER, VIEW_NAME, 'VIEW' FROM ALL_VIEWS WHERE {USER_SCHEMAS} \
         ORDER BY 1, 2"
    )
}

/// Whether a listed object's kind is a view.
pub fn is_view(kind: &str) -> bool {
    kind.trim() == "VIEW"
}

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_data::connect::{Pred, SortKey};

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
            col("ID", RemoteType::Decimal),
            col("na\"me", RemoteType::Text),
            col("DAY", RemoteType::DateTime),
        ]
    }

    #[test]
    fn selects_fold_filters_sorts_and_limits() {
        let q = RemoteQuery {
            table: vec!["S.T".into()],
            columns: Some(vec!["DAY".into(), "ID".into()]),
            filter: vec![
                Pred::Compare {
                    column: "ID".into(),
                    op: CmpOp::Ne,
                    value: Literal::Int(-3),
                },
                Pred::Compare {
                    column: "DAY".into(),
                    op: CmpOp::Ge,
                    value: Literal::Date {
                        year: 2026,
                        month: 1,
                        day: 2,
                    },
                },
                Pred::In {
                    column: "na\"me".into(),
                    values: vec![Literal::Text("O'B".into())],
                },
                Pred::In {
                    column: "ID".into(),
                    values: vec![],
                },
            ],
            sort: vec![
                SortKey {
                    column: "DAY".into(),
                    descending: true,
                },
                SortKey {
                    column: "ID".into(),
                    descending: false,
                },
            ],
            limit: Some(10),
            ..Default::default()
        };
        assert_eq!(
            select(&q, "\"S\".\"T\"", &cols()).unwrap(),
            "SELECT \"DAY\", \"ID\" FROM \"S\".\"T\" WHERE (\"ID\" <> -3 OR \"ID\" IS NULL) \
             AND \"DAY\" >= DATE '2026-01-02' AND \"na\"\"me\" IN ('O''B') AND 1 = 0 \
             ORDER BY \"DAY\" DESC NULLS LAST, \"ID\" ASC NULLS FIRST FETCH FIRST 10 ROWS ONLY"
        );
        let none = RemoteQuery {
            limit: Some(0),
            ..Default::default()
        };
        assert_eq!(
            select(&none, "T", &cols()).unwrap(),
            "SELECT * FROM (SELECT \"ID\", \"na\"\"me\", \"DAY\" FROM T) \"bicraft_none\" WHERE 1 = 0"
        );
        for refused in [Literal::Logical(true), Literal::Text(String::new())] {
            let q = RemoteQuery {
                filter: vec![Pred::Compare {
                    column: "ID".into(),
                    op: CmpOp::Eq,
                    value: refused,
                }],
                ..Default::default()
            };
            assert!(select(&q, "T", &cols()).is_err());
        }
        assert_eq!(path(&["a\"", "b"]), "\"a\"\"\".\"b\"");
        assert!(objects().contains("ALL_VIEWS") && objects().contains("ORACLE_MAINTAINED"));
        assert!(is_view("VIEW") && !is_view("TABLE"));
    }

    /// Oracle's NaN is greater than every number, M's than none.
    #[test]
    fn a_nan_is_not_greater_than_a_number() {
        let asked = |op, ty| {
            let filter = vec![Pred::Compare {
                column: "D".into(),
                op,
                value: Literal::Int(5),
            }];
            let q = RemoteQuery {
                filter,
                ..RemoteQuery::default()
            };
            select(&q, "T", &[col("D", ty)]).unwrap()
        };
        let sql = asked(CmpOp::Ge, RemoteType::Double);
        assert!(sql.ends_with("WHERE (\"D\" >= 5 AND \"D\" IS NOT NAN)"), "{sql}");
        assert!(!asked(CmpOp::Lt, RemoteType::Double).contains("NAN"));
        assert!(!asked(CmpOp::Ge, RemoteType::Decimal).contains("NAN"));
    }
}
