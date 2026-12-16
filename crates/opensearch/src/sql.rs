//! The SQL statements BIcraft sends, in either dialect ([`Dialect`]). OpenSearch's SQL plugin
//! (OpenSearch documentation, *SQL*: *Metadata queries*, *Identifiers*, *Basic queries*): `SHOW
//! TABLES LIKE %` for the index list, `DESCRIBE TABLES LIKE '<index>'` for an index's fields.
//! Elasticsearch's SQL (Elastic documentation, *SQL language*: *Lexical structure*, *SHOW TABLES*,
//! *SHOW COLUMNS*): `SHOW TABLES` and `SHOW COLUMNS FROM "<index>"`. Then, in both, the `SELECT`
//! of a folded query.
//!
//! Names are delimited, with backticks for OpenSearch and double quotes for Elasticsearch (an index
//! or field name with `-`, `.` or other characters is one identifier then); a name holding the
//! delimiter or a control character is refused. Only the column selection and null tests fold
//! into the `SELECT` (the columns are not comparable, [`crate::answer::column`]); a row limit is
//! applied while reading, by closing the cursor.
//!
//! Role: write sql

use bicraft_data::connect::{Pred, RemoteQuery};

use crate::Dialect;

/// The index list, and the column of its answer that names each index.
pub fn tables(d: Dialect) -> (&'static str, &'static str) {
    match d {
        Dialect::OpenSearch => ("SHOW TABLES LIKE %", "TABLE_NAME"),
        Dialect::Elasticsearch => ("SHOW TABLES", "name"),
    }
}

/// Longest name accepted in a statement (characters).
const MAX_NAME: usize = 1024;

fn quote(d: Dialect) -> char {
    match d {
        Dialect::OpenSearch => '`',
        Dialect::Elasticsearch => '"',
    }
}

fn checked(d: Dialect, name: &str) -> Result<&str, String> {
    let q = quote(d);
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(|c| c == q || c.is_control()) {
        return Err(format!(
            "`{}` is not a name BIcraft can write in an {} SQL statement (1 to {MAX_NAME} characters, no {})",
            name.chars().take(80).collect::<String>(),
            d.product(),
            match d {
                Dialect::OpenSearch => "backtick",
                Dialect::Elasticsearch => "double quote",
            }
        ));
    }
    Ok(name)
}

/// `name` delimited as the dialect writes identifiers.
pub fn ident(d: Dialect, name: &str) -> Result<String, String> {
    let q = quote(d);
    Ok(format!("{q}{}{q}", checked(d, name)?))
}

/// The fields of `index`. OpenSearch: a `LIKE` pattern as a string literal (`'` doubled); its `_`
/// and `%` match more indexes, so the answer is filtered on the exact name. Elasticsearch: the
/// index as an identifier.
pub fn describe(d: Dialect, index: &str) -> Result<String, String> {
    Ok(match d {
        Dialect::OpenSearch => format!(
            "DESCRIBE TABLES LIKE '{}'",
            checked(d, index)?.replace('\'', "''")
        ),
        Dialect::Elasticsearch => format!("SHOW COLUMNS FROM {}", ident(d, index)?),
    })
}

fn condition(d: Dialect, p: &Pred) -> Result<String, String> {
    Ok(match p {
        Pred::IsNull(c) => format!("{} IS NULL", ident(d, c)?),
        Pred::NotNull(c) => format!("{} IS NOT NULL", ident(d, c)?),
        Pred::And(v) if !v.is_empty() => {
            let parts: Result<Vec<String>, String> = v.iter().map(|p| condition(d, p)).collect();
            format!("({})", parts?.join(" AND "))
        }
        Pred::Or(v) if !v.is_empty() => {
            let parts: Result<Vec<String>, String> = v.iter().map(|p| condition(d, p)).collect();
            format!("({})", parts?.join(" OR "))
        }
        _ => return Err(format!("{}: only null tests fold into the SQL", d.product())),
    })
}

/// The `SELECT` of `q` over `index`, reading `columns` (the query's own, else the index's
/// readable fields); no sort, grouping or join (the source folds none).
pub fn select(d: Dialect, q: &RemoteQuery, index: &str, columns: &[String]) -> Result<String, String> {
    if !q.sort.is_empty() || q.group.is_some() || !q.joins.is_empty() {
        return Err(format!(
            "{}: a sort, grouping or join does not fold into the SQL",
            d.product()
        ));
    }
    if columns.is_empty() {
        return Err(format!("{}: the query reads no column", d.product()));
    }
    let list: Result<Vec<String>, String> = columns.iter().map(|c| ident(d, c)).collect();
    let mut sql = format!("SELECT {} FROM {}", list?.join(", "), ident(d, index)?);
    if !q.filter.is_empty() {
        let parts: Result<Vec<String>, String> = q.filter.iter().map(|p| condition(d, p)).collect();
        sql.push_str(" WHERE ");
        sql.push_str(&parts?.join(" AND "));
    }
    Ok(sql)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_data::connect::{CmpOp, Literal};

    #[test]
    fn statements() {
        assert_eq!(
            describe(Dialect::OpenSearch, "o'neil_logs").unwrap(),
            "DESCRIBE TABLES LIKE 'o''neil_logs'"
        );
        let q = RemoteQuery {
            table: vec!["logs-2026.01".into()],
            filter: vec![
                Pred::NotNull("a.b".into()),
                Pred::Or(vec![Pred::IsNull("c".into()), Pred::IsNull("d".into())]),
            ],
            ..RemoteQuery::default()
        };
        assert_eq!(
            select(
                Dialect::OpenSearch,
                &q,
                "logs-2026.01",
                &["a.b".into(), "c".into()]
            )
            .unwrap(),
            "SELECT `a.b`, `c` FROM `logs-2026.01` WHERE `a.b` IS NOT NULL AND (`c` IS NULL OR `d` IS NULL)"
        );
        assert!(
            ident(Dialect::OpenSearch, "a`b").is_err()
                && ident(Dialect::OpenSearch, "").is_err()
                && ident(Dialect::OpenSearch, "a\nb").is_err()
        );
        let compare = RemoteQuery {
            filter: vec![Pred::Compare {
                column: "c".into(),
                op: CmpOp::Eq,
                value: Literal::Int(1),
            }],
            ..RemoteQuery::default()
        };
        assert!(select(Dialect::OpenSearch, &compare, "i", &["c".into()]).is_err());
        // Elasticsearch: double quotes, the index's columns by SHOW COLUMNS
        let es = Dialect::Elasticsearch;
        assert_eq!(
            select(es, &q, "logs-2026.01", &["a.b".into(), "c".into()]).unwrap(),
            "SELECT \"a.b\", \"c\" FROM \"logs-2026.01\" WHERE \"a.b\" IS NOT NULL AND (\"c\" IS NULL OR \"d\" IS NULL)"
        );
        assert_eq!(describe(es, "o'neil").unwrap(), "SHOW COLUMNS FROM \"o'neil\"");
        assert!(ident(es, "a\"b").is_err() && ident(es, "a`b").is_ok());
    }
}
