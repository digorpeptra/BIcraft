//! The tables `AzureStorage.Tables` returns (Azure Table Storage, see the crate's documentation
//! and docs/formats/azure-storage.md).
//!
//! - The account's tables (`Name`, `Data`), paged by `x-ms-continuation-NextTableName` (*Query
//!   Tables*, `GET /Tables`).
//! - A table's `Data`, read when it is used: its entities (*Query Entities*, `GET /<table>()`),
//!   paged by `x-ms-continuation-NextPartitionKey` and `-NextRowKey`, one row each:
//!   `PartitionKey`, `RowKey`, `Timestamp` (a UTC datetime) and `Content`, a record of the
//!   entity's other properties in the answer's order, typed by their `odata.type` annotations
//!   (`Edm.Int64`, `Edm.DateTime`, `Edm.Binary`, `Edm.Guid` as text…). Microsoft Learn documents
//!   neither table's columns: these are bicraft's, so that a query expanding the `Content`
//!   record column runs; they are not compared with Power BI Desktop.
//!
//! Every listing is bounded in pages, bytes and rows; a continuation repeated is an error.
//!
//! Role: read table (import-mode)

use std::sync::Arc;

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, Lazy, LazyRows, NavEntry, RemoteColumn, RemoteQuery, RemoteRows,
    RemoteType, RemoteValue, Source,
};

use crate::answer;
use crate::client::{self, PRODUCT};
use crate::files::{Account, limit_rows};

/// Whether `name` is a table name the Table service accepts (Learn, *Understanding the Table
/// service data model*: a letter, then 2 to 62 letters or digits).
pub(crate) fn valid_table(name: &str) -> bool {
    let b = name.as_bytes();
    (3..=63).contains(&b.len())
        && b.first().is_some_and(u8::is_ascii_alphabetic)
        && b.iter().all(u8::is_ascii_alphanumeric)
}

fn col(name: &str, ty: RemoteType) -> RemoteColumn {
    RemoteColumn {
        name: name.into(),
        ty,
        comparable: false,
        padded_text: false,
        binary_collation: None,
    }
}

fn table_columns() -> Vec<RemoteColumn> {
    vec![col("Name", RemoteType::Text), col("Data", RemoteType::Table)]
}

fn entity_columns() -> Vec<RemoteColumn> {
    vec![
        col("PartitionKey", RemoteType::Text),
        col("RowKey", RemoteType::Text),
        col("Timestamp", RemoteType::DateTime),
        col("Content", RemoteType::Record),
    ]
}

fn unreadable(m: String, max: usize) -> ConnectError {
    if m.contains("more than") && m.contains("items") {
        limit_rows(max)
    } else {
        client::net(format!("{PRODUCT}: {m}"))
    }
}

/// The pages of a Table service listing of `resource`, each read by `read`, continued by the
/// headers `names` (lower case) of each answer, sent back as the query parameters `params`.
fn pages<T>(
    account: &Account,
    resource: &str,
    names: &[&str],
    params: &[&str],
    max: usize,
    read: fn(&[u8], usize) -> Result<Vec<T>, String>,
) -> Result<Vec<T>, ConnectError> {
    let mut out = Vec::new();
    let mut next: Vec<(&str, String)> = Vec::new();
    for _ in 0..account.max_pages {
        let q: Vec<(&str, &str)> = next.iter().map(|(n, v)| (*n, v.as_str())).collect();
        let a = account
            .client
            .get_table(account.credential()?, resource, &q, account.max_page_bytes)?;
        let left = max.saturating_sub(out.len());
        out.extend(read(&a.body, left).map_err(|m| unreadable(m, max))?);
        let following: Vec<(&str, String)> = names
            .iter()
            .zip(params)
            .filter_map(|(h, p)| a.next(h).map(|v| (*p, v.to_string())))
            .collect();
        if following.is_empty() {
            return Ok(out);
        }
        if following == next {
            return Err(client::net(format!(
                "{PRODUCT}: the listing gave the same continuation twice"
            )));
        }
        next = following;
    }
    Err(client::limit(format!(
        "{PRODUCT}: the listing has more than {} pages",
        account.max_pages
    )))
}

/// The entities of a table, read when its `Data` is used.
#[derive(Debug)]
struct EntityRows {
    account: Arc<Account>,
    table: String,
}

impl LazyRows for EntityRows {
    fn rows(&self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if !valid_table(&self.table) {
            return Err(ConnectError::new(
                ConnectErrorKind::DataSource,
                format!(
                    "{PRODUCT}: `{}` is not a table name (a letter, then 2 to 62 letters or digits)",
                    self.table.chars().take(80).collect::<String>()
                ),
            ));
        }
        let entities = pages(
            &self.account,
            &format!("{}()", self.table),
            &["nextpartitionkey", "nextrowkey"],
            &["NextPartitionKey", "NextRowKey"],
            max_rows,
            answer::read_entities,
        )?;
        let text = |t: Option<String>| t.map_or(RemoteValue::Null, RemoteValue::Text);
        let rows = entities
            .into_iter()
            .map(|e| {
                vec![
                    text(e.partition_key),
                    text(e.row_key),
                    e.timestamp,
                    RemoteValue::Record(e.properties),
                ]
            })
            .collect();
        Ok(RemoteRows {
            columns: entity_columns(),
            rows,
        })
    }
}

/// One `AzureStorage.Tables` call: the account's tables (nothing folds into it).
pub(crate) struct TablesCall {
    account: Arc<Account>,
    rows: Option<RemoteRows>,
}

impl TablesCall {
    pub(crate) fn new(account: Account) -> Self {
        Self {
            account: Arc::new(account),
            rows: None,
        }
    }

    fn read(&mut self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if let Some(r) = &self.rows {
            return Ok(r.clone());
        }
        let names = pages(
            &self.account,
            "Tables",
            &["nexttablename"],
            &["NextTableName"],
            max_rows,
            answer::read_tables,
        )?;
        let rows = names
            .into_iter()
            .map(|n| {
                vec![
                    RemoteValue::Text(n.clone()),
                    RemoteValue::Rows(Lazy(Arc::new(EntityRows {
                        account: Arc::clone(&self.account),
                        table: n,
                    }))),
                ]
            })
            .collect();
        let r = RemoteRows {
            columns: table_columns(),
            rows,
        };
        self.rows = Some(r.clone());
        Ok(r)
    }
}

impl Source for TablesCall {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            "AzureStorage.Tables returns a table",
        ))
    }

    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(table_columns())
    }

    fn fetch(&mut self, _: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let r = self.read(max_rows)?;
        if r.rows.len() > max_rows {
            return Err(limit_rows(max_rows));
        }
        Ok(r)
    }

    fn root_is_table(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_names() {
        for ok in ["abc", "Customers", "t2026x", &"a".repeat(63)] {
            assert!(valid_table(ok), "{ok}");
        }
        for bad in [
            "ab",
            "1abc",
            "my-table",
            "a b",
            "t()",
            "",
            &"a".repeat(64),
            "tablé",
        ] {
            assert!(!valid_table(bad), "{bad}");
        }
    }
}
