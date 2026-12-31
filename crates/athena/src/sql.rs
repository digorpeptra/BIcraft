//! The SQL the Athena connector sends for a folded query ([`RemoteQuery`]): a column selection,
//! a row filter in M semantics, a sort and a row limit, written in the SQL of Athena's engine
//! (AWS, *SQL reference for Athena*: its DML is Trino's): names quoted with double quotes (a
//! double quote doubled), `'…'` text with `'` doubled, `DATE 'yyyy-mm-dd'`, `true`/`false`,
//! `ORDER BY … NULLS FIRST`/`NULLS LAST` (M's order), `LIMIT n`, `1 = 0` for an empty `IN`; a
//! text holding a NUL character as a Unicode literal (`U&'…\0000…'`). Groupings and joins are not
//! folded (the evaluator runs them over the rows).
//!
//! Role: write sql

use bicraft_data::connect::{Literal, RemoteColumn, RemoteQuery};
use bicraft_data::sql_text::{self, Dialect};

/// `"name"`.
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `"catalog"."database"."table"`.
pub fn path(names: &[&str]) -> String {
    names.iter().map(|n| ident(n)).collect::<Vec<_>>().join(".")
}

fn literal(v: &Literal) -> Result<String, String> {
    Ok(match v {
        Literal::Logical(b) => if *b { "true" } else { "false" }.to_string(),
        Literal::Int(n) => n.to_string(),
        Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) | Literal::Fraction { .. } => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
        Literal::Text(t) if t.contains('\0') => {
            let mut out = String::from("U&'");
            for c in t.chars() {
                match c {
                    '\0' => out.push_str("\\0000"),
                    '\\' => out.push_str("\\\\"),
                    '\'' => out.push_str("''"),
                    c => out.push(c),
                }
            }
            out.push('\'');
            out
        }
        Literal::Text(t) => format!("'{}'", t.replace('\'', "''")),
        Literal::Date { year, month, day } => {
            if !(0..=9999).contains(year) {
                return Err(format!("the year {year} is outside the dates written (0–9999)"));
            }
            format!("DATE '{year:04}-{month:02}-{day:02}'")
        }
    })
}

struct Athena;

impl Dialect for Athena {
    fn ident(&self, name: &str) -> String {
        ident(name)
    }

    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        literal(v)
    }

    fn never(&self) -> &'static str {
        "1 = 0"
    }
}

/// `SELECT … FROM table [WHERE …] [ORDER BY …] [LIMIT n]` over `table` (a quoted name) whose
/// columns are `columns`.
pub fn select(q: &RemoteQuery, table: &str, columns: &[RemoteColumn]) -> Result<String, String> {
    if q.group.is_some() || !q.joins.is_empty() {
        return Err("Amazon Athena folds no grouping or join".into());
    }
    sql_text::select_limit(
        &mut Athena,
        q,
        table,
        columns,
        &[],
        ("ASC NULLS FIRST", "DESC NULLS LAST"),
        |_, _, _, _| Err("Amazon Athena folds no grouping".into()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_data::connect::{CmpOp, Pred, RemoteType, SortKey};

    #[test]
    fn a_folded_select() {
        let col = |n: &str, ty| RemoteColumn {
            name: n.into(),
            ty,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        };
        let cols = [col("id", RemoteType::Int64), col("na\"me", RemoteType::Text)];
        let q = RemoteQuery {
            table: vec!["c".into(), "d".into(), "t".into()],
            columns: Some(vec!["na\"me".into()]),
            filter: vec![Pred::Compare {
                column: "na\"me".into(),
                op: CmpOp::Eq,
                value: Literal::Text("O'Neil".into()),
            }],
            sort: vec![SortKey {
                column: "id".into(),
                descending: true,
            }],
            limit: Some(5),
            ..RemoteQuery::default()
        };
        let sql = select(&q, &path(&["c", "d", "t"]), &cols).unwrap();
        assert_eq!(
            sql,
            "SELECT \"na\"\"me\" FROM \"c\".\"d\".\"t\" WHERE \"na\"\"me\" = 'O''Neil' ORDER BY \"id\" DESC NULLS LAST LIMIT 5"
        );
        let nul = RemoteQuery {
            filter: vec![Pred::Compare {
                column: "na\"me".into(),
                op: CmpOp::Eq,
                value: Literal::Text("a\0".into()),
            }],
            ..q
        };
        assert!(
            select(&nul, "t", &cols)
                .unwrap()
                .ends_with("= U&'a\\0000' ORDER BY \"id\" DESC NULLS LAST LIMIT 5")
        );
    }
}
