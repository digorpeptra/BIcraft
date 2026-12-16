//! The navigation table and tables of `CosmosDB.Contents(host [, options])`, the Azure Cosmos DB
//! v2 connector (Microsoft Learn, *Azure Cosmos DB v2*; docs/formats/cosmosdb.md):
//!
//! - the account's databases (`Name`, `Kind = "Database"`), each a navigation table of its
//!   containers (`Name`, `Kind = "Table"`), navigated by `Name` and `Kind`;
//! - a container's table: one row per document, one column per top-level property whose values
//!   are text, numbers, logicals or null in the first [`SAMPLE`] documents (Learn: the schema is
//!   inferred from a sample of the first 1,000 documents; the connector does not support arrays,
//!   objects and other complex values, so a property holding one is left out). A property absent
//!   from the sample is not a column; a later document whose property holds a value of another
//!   type than its column is a catchable source error naming the property.
//!
//! The table's rows are read once per query, every page, bounded as the v1 tables are
//! ([`crate::tables`]); a row limit alone reads only the first pages. Filters, sorts and
//! aggregates are not sent to the service: no column is marked comparable, so the evaluator keeps
//! them, but for null tests, which run here on the rows read.
//!
//! Role: read table (import-mode)

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, NavEntry, RemoteColumn, RemoteQuery, RemoteRows, RemoteType, RemoteValue,
    Source,
};
use serde_json::Value;

use crate::client::PRODUCT;
use crate::tables::{ALL_DOCUMENTS, Account, Cap};

/// How many documents the schema is read from (Learn: the first 1,000).
pub const SAMPLE: usize = 1000;
/// Most databases or containers listed.
const MAX_LIST: usize = 100_000;
/// Most columns a container's table may have.
const MAX_COLUMNS: usize = 4096;

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message.into())
}

fn source_error(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::DataSource, message.into())
}

fn entry(name: String, kind: &str, leaf: bool) -> NavEntry {
    NavEntry {
        name,
        kind: kind.to_string(),
        leaf,
        fields: Vec::new(),
    }
}

/// The type of one property over the sample: `None` while only nulls were seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Scalar(Option<RemoteType>),
    /// An object or an array: not a column.
    Complex,
}

/// The type of a JSON scalar; `None` for null, `Err` for an object or array.
fn type_of(v: &Value) -> Result<Option<RemoteType>, ()> {
    Ok(match v {
        Value::Null => None,
        Value::Bool(_) => Some(RemoteType::Logical),
        Value::Number(n) if n.as_i64().is_some() => Some(RemoteType::Int64),
        Value::Number(_) => Some(RemoteType::Double),
        Value::String(_) => Some(RemoteType::Text),
        Value::Array(_) | Value::Object(_) => return Err(()),
    })
}

/// Two types of one property: whole and fractional numbers are numbers, other pairs `any`.
fn merge(a: Option<RemoteType>, b: Option<RemoteType>) -> Option<RemoteType> {
    match (a, b) {
        (None, x) | (x, None) => x,
        (Some(x), Some(y)) if x == y => Some(x),
        (Some(RemoteType::Int64 | RemoteType::Double), Some(RemoteType::Int64 | RemoteType::Double)) => {
            Some(RemoteType::Double)
        }
        _ => Some(RemoteType::Any),
    }
}

/// The columns of a container read from `sample`, its first documents: each top-level property
/// with scalar values, in the order it first appears; a property that only held null is `any`.
pub fn schema(sample: &[Value]) -> Result<Vec<RemoteColumn>, ConnectError> {
    let mut order: Vec<String> = Vec::new();
    let mut seen: HashMap<String, Seen> = HashMap::new();
    for doc in sample {
        let Value::Object(o) = doc else {
            return Err(source_error(format!(
                "{PRODUCT}: a document is not a JSON object"
            )));
        };
        for (k, v) in o {
            let now = match type_of(v) {
                Ok(t) => Seen::Scalar(t),
                Err(()) => Seen::Complex,
            };
            match seen.get_mut(k) {
                Some(s) => {
                    *s = match (*s, now) {
                        (Seen::Scalar(a), Seen::Scalar(b)) => Seen::Scalar(merge(a, b)),
                        _ => Seen::Complex,
                    }
                }
                None => {
                    if order.len() >= MAX_COLUMNS {
                        return Err(ConnectError::new(
                            ConnectErrorKind::Limit,
                            format!("{PRODUCT}: the documents have more than {MAX_COLUMNS} properties"),
                        ));
                    }
                    order.push(k.clone());
                    seen.insert(k.clone(), now);
                }
            }
        }
    }
    Ok(order
        .into_iter()
        .filter_map(|name| match seen.get(&name) {
            Some(Seen::Scalar(t)) => Some(RemoteColumn {
                ty: t.unwrap_or(RemoteType::Any),
                name,
                comparable: false,
                padded_text: false,
                binary_collation: None,
            }),
            _ => None,
        })
        .collect())
}

/// The value of a document's property in its column, or why it does not fit.
fn cell(v: Option<&Value>, col: &RemoteColumn) -> Result<RemoteValue, String> {
    let kind = |v: &Value| match v {
        Value::Bool(_) => "a logical",
        Value::Number(_) => "a number",
        Value::String(_) => "text",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
        Value::Null => "null",
    };
    let wrong = |v: &Value| {
        format!(
            "the property `{}` of a document is {}, not the type its column has in the first {SAMPLE} \
             documents (the schema is read from them)",
            col.name.chars().take(80).collect::<String>(),
            kind(v)
        )
    };
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(RemoteValue::Null);
    };
    Ok(match (col.ty, v) {
        (RemoteType::Logical, Value::Bool(b)) => RemoteValue::Logical(*b),
        (RemoteType::Int64, Value::Number(n)) => match n.as_i64() {
            Some(i) => RemoteValue::Int(i),
            None => return Err(wrong(v)),
        },
        (RemoteType::Double | RemoteType::Any, Value::Number(n)) => match (col.ty, n.as_i64()) {
            (RemoteType::Any, Some(i)) => RemoteValue::Int(i),
            _ => n.as_f64().map_or(RemoteValue::Null, RemoteValue::Double),
        },
        (RemoteType::Text | RemoteType::Any, Value::String(s)) => RemoteValue::Text(s.clone()),
        (RemoteType::Any, Value::Bool(b)) => RemoteValue::Logical(*b),
        _ => return Err(wrong(v)),
    })
}

/// The rows of `docs` in `columns`.
pub fn rows(docs: &[Value], columns: &[RemoteColumn]) -> Result<Vec<Vec<RemoteValue>>, ConnectError> {
    docs.iter()
        .map(|d| {
            let Value::Object(o) = d else {
                return Err(source_error(format!(
                    "{PRODUCT}: a document is not a JSON object"
                )));
            };
            columns
                .iter()
                .map(|c| cell(o.get(&c.name), c).map_err(|m| source_error(format!("{PRODUCT}: {m}"))))
                .collect()
        })
        .collect()
}

/// One `CosmosDB.Contents` call: the account's databases and containers.
pub(crate) struct Navigator {
    account: Arc<Account>,
    /// The columns of each container read, by `[database, container]`.
    schemas: HashMap<(String, String), Vec<RemoteColumn>>,
}

impl Navigator {
    pub(crate) fn new(account: Account) -> Self {
        Self {
            account: Arc::new(account),
            schemas: HashMap::new(),
        }
    }

    fn container(path: &[String]) -> Result<(&str, &str), ConnectError> {
        match path {
            [db, coll] => Ok((db, coll)),
            _ => Err(unsupported(
                "CosmosDB.Contents: a table is a database's container (database, then container)",
            )),
        }
    }

    /// The documents of a container: the first `first` only when given, else every one (at
    /// most `max_rows`).
    fn documents(&self, db: &str, coll: &str, cap: Cap) -> Result<Vec<Value>, ConnectError> {
        let link = format!("dbs/{db}/colls/{coll}");
        self.account.read_pages(
            &["dbs", db, "colls", coll, "docs"],
            "docs",
            &link,
            Some(ALL_DOCUMENTS),
            "Documents",
            cap,
        )
    }
}

impl Source for Navigator {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        Ok(match (path.len(), kind) {
            (0, Some("Database")) => Some(entry(name.to_string(), "Database", false)),
            (1, Some("Table")) => Some(entry(name.to_string(), "Table", true)),
            _ => None,
        })
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(match path {
            [] => self
                .account
                .ids(&["dbs"], "dbs", "", "Databases", MAX_LIST)?
                .into_iter()
                .map(|n| entry(n, "Database", false))
                .collect(),
            [db] => {
                let link = format!("dbs/{db}");
                self.account
                    .ids(
                        &["dbs", db, "colls"],
                        "colls",
                        &link,
                        "DocumentCollections",
                        MAX_LIST,
                    )?
                    .into_iter()
                    .map(|n| entry(n, "Table", true))
                    .collect()
            }
            _ => {
                return Err(unsupported(
                    "CosmosDB.Contents: navigation goes two levels deep (database, container)",
                ));
            }
        })
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let (db, coll) = Self::container(path)?;
        let k = (db.to_string(), coll.to_string());
        if let Some(c) = self.schemas.get(&k) {
            return Ok(c.clone());
        }
        let sample = self.documents(db, coll, Cap::First(SAMPLE))?;
        let cols = schema(&sample)?;
        self.schemas.insert(k, cols.clone());
        Ok(cols)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if q.group.is_some() || !q.joins.is_empty() || !q.sort.is_empty() {
            return Err(unsupported(
                "CosmosDB.Contents: bicraft sends no grouping, join or sort to Azure Cosmos DB",
            ));
        }
        let all = self.columns(&q.table)?;
        let (db, coll) = Self::container(&q.table)?;
        let limit = q.limit.map(|l| usize::try_from(l).unwrap_or(usize::MAX));
        // a row limit without a filter reads only the pages it needs
        let cap = match limit {
            Some(l) if q.filter.is_empty() && l <= max_rows => Cap::First(l),
            _ => Cap::Error(max_rows),
        };
        let docs = self.documents(db, coll, cap)?;
        let mut rows = rows(&docs, &all)?;
        if !q.filter.is_empty() {
            let mut kept = Vec::with_capacity(rows.len());
            for r in rows {
                let at = |name: &str| {
                    all.iter()
                        .position(|c| c.name == name)
                        .and_then(|i| r.get(i))
                        .cloned()
                };
                let mut keep = true;
                for p in &q.filter {
                    keep &= p.holds(&at).ok_or_else(|| {
                        unsupported("CosmosDB.Contents: a filter bicraft cannot apply here")
                    })?;
                }
                if keep {
                    kept.push(r);
                }
            }
            rows = kept;
        }
        if let Some(l) = limit {
            rows.truncate(l);
        }
        let Some(names) = &q.columns else {
            return Ok(RemoteRows { columns: all, rows });
        };
        let at: Vec<usize> = names
            .iter()
            .map(|n| {
                all.iter()
                    .position(|c| &c.name == n)
                    .ok_or_else(|| source_error(format!("{PRODUCT}: no column `{n}`")))
            })
            .collect::<Result<_, _>>()?;
        let columns = at.iter().filter_map(|&i| all.get(i).cloned()).collect();
        let rows = rows
            .into_iter()
            .map(|r| {
                at.iter()
                    .map(|&i| r.get(i).cloned().unwrap_or(RemoteValue::Null))
                    .collect()
            })
            .collect();
        Ok(RemoteRows { columns, rows })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_schema_keeps_scalar_properties_of_the_sample() {
        let sample = vec![
            json!({"id": "1", "n": 1, "x": 1, "tags": ["a"], "c": {"d": 1}, "z": null, "m": "a"}),
            json!({"id": "2", "n": 2, "x": 1.5, "tags": null, "late": true, "m": 3}),
        ];
        let cols = schema(&sample).unwrap();
        let shown: Vec<(&str, RemoteType)> = cols.iter().map(|c| (c.name.as_str(), c.ty)).collect();
        assert_eq!(
            shown,
            [
                ("id", RemoteType::Text),
                ("n", RemoteType::Int64),
                ("x", RemoteType::Double),
                ("z", RemoteType::Any),
                ("m", RemoteType::Any),
                ("late", RemoteType::Logical),
            ]
        );
        assert!(cols.iter().all(|c| !c.comparable));
        let r = rows(&[json!({"n": 7, "x": 2, "m": false, "other": 1})], &cols).unwrap();
        assert_eq!(
            r,
            [vec![
                RemoteValue::Null,
                RemoteValue::Int(7),
                RemoteValue::Double(2.0),
                RemoteValue::Null,
                RemoteValue::Logical(false),
                RemoteValue::Null,
            ]]
        );
        // a value of another type than the sample's is an error naming the property
        let e = rows(&[json!({"n": "seven"})], &cols).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::DataSource);
        assert!(e.message.contains("`n`"), "{}", e.message);
        assert!(rows(&[json!([1])], &cols).is_err());
        assert!(schema(&[json!("x")]).is_err());
    }
}
