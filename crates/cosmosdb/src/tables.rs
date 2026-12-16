//! The tables `DocumentDB.Contents` returns (see the crate's documentation and
//! docs/formats/cosmosdb.md):
//!
//! - the account's databases (`id`, `Collections`), *List Databases* (`GET /dbs`);
//! - a database's collections (`db_id`, `id`, `Documents`), *List Collections*
//!   (`GET /dbs/<db>/colls`);
//! - a collection's documents (`Document`, a record per document), *Query Documents*
//!   (`POST /dbs/<db>/colls/<coll>/docs` with `SELECT * FROM root`, across partitions).
//!
//! Every listing and query follows `x-ms-continuation` to its last page, at most
//! [`crate::Settings::max_pages`] pages of [`crate::Settings::max_page_bytes`] each and the
//! evaluator's row cap; a continuation sent back twice in a row is an error. A nested table is
//! read when it is used.
//!
//! Role: read table (import-mode)

use std::sync::{Arc, OnceLock};

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, Lazy, LazyRows, NavEntry, RemoteColumn, RemoteQuery, RemoteRows,
    RemoteType, RemoteValue, Source,
};

use crate::answer;
use crate::client::{self, Client, PRODUCT, Request};
use crate::{AccountKey, CredentialProvider, Endpoint, Level, Settings};

/// The body of the query that reads a collection's documents.
pub(crate) const ALL_DOCUMENTS: &[u8] = br#"{"query":"SELECT * FROM root","parameters":[]}"#;

/// How many items a listing or query may hold.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Cap {
    /// At most this many; more is a row-limit error.
    Error(usize),
    /// The first this many; the pages after them are not read (a sample).
    First(usize),
}

/// One account a call reads, shared by its lazy tables.
pub(crate) struct Account {
    client: Client,
    provider: CredentialProvider,
    /// The account as credentials are keyed ([`crate::key`]).
    key: String,
    credential: OnceLock<Result<AccountKey, String>>,
    max_pages: usize,
    max_page_bytes: u64,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Account({})", self.key)
    }
}

pub(crate) fn limit_rows(max: usize) -> ConnectError {
    client::limit(format!("{PRODUCT}: more than {max} rows"))
}

impl Account {
    pub(crate) fn new(
        endpoint: Endpoint,
        settings: &Settings,
        provider: CredentialProvider,
        text: &str,
    ) -> Self {
        Self::retrying(endpoint, settings, provider, text, client::RETRY_THROTTLED)
    }

    /// As [`Account::new`], sending again the answers of the statuses `retried`.
    pub(crate) fn retrying(
        endpoint: Endpoint,
        settings: &Settings,
        provider: CredentialProvider,
        text: &str,
        retried: &'static [u16],
    ) -> Self {
        Self {
            client: Client::new(&endpoint, settings, retried),
            provider,
            key: crate::key(text),
            credential: OnceLock::new(),
            max_pages: settings.max_pages,
            max_page_bytes: settings.max_page_bytes,
        }
    }

    /// The account's key, asked once.
    fn credential(&self) -> Result<&AccountKey, ConnectError> {
        self.credential
            .get_or_init(|| (self.provider)(&self.key))
            .as_ref()
            .map_err(|m| ConnectError::new(ConnectErrorKind::Credentials, m.clone()))
    }

    /// Every page of a listing or query, the array `field` of each, at most `max` items in all
    /// (more is a row-limit error).
    fn pages(
        &self,
        segments: &[&str],
        resource_type: &str,
        resource_link: &str,
        query: Option<&[u8]>,
        field: &str,
        max: usize,
    ) -> Result<Vec<serde_json::Value>, ConnectError> {
        self.read_pages(
            segments,
            resource_type,
            resource_link,
            query,
            field,
            Cap::Error(max),
        )
    }

    /// As [`Account::pages`], within `cap`.
    pub(crate) fn read_pages(
        &self,
        segments: &[&str],
        resource_type: &str,
        resource_link: &str,
        query: Option<&[u8]>,
        field: &str,
        cap: Cap,
    ) -> Result<Vec<serde_json::Value>, ConnectError> {
        let (max, first) = match cap {
            Cap::Error(n) => (n, false),
            Cap::First(n) => (n, true),
        };
        let key = self.credential()?;
        let mut out = Vec::new();
        let mut continuation: Option<String> = None;
        for _ in 0..self.max_pages {
            let r = Request {
                segments,
                resource_type,
                resource_link,
                query,
                continuation: continuation.as_deref(),
            };
            let a = self.client.send(key, &r, self.max_page_bytes)?;
            let left = if first {
                usize::MAX
            } else {
                max.saturating_sub(out.len())
            };
            let page = answer::read_page(&a.body, field, left).map_err(|m| {
                if m.contains("more than") {
                    limit_rows(max)
                } else {
                    client::net(format!("{PRODUCT}: {m}"))
                }
            })?;
            out.extend(page.items);
            if first && out.len() >= max {
                out.truncate(max);
                return Ok(out);
            }
            match a.continuation {
                Some(n) if continuation.as_deref() != Some(n.as_str()) => continuation = Some(n),
                Some(_) => {
                    return Err(client::net(format!(
                        "{PRODUCT}: the service gave the same continuation twice"
                    )));
                }
                None => return Ok(out),
            }
        }
        Err(client::limit(format!(
            "{PRODUCT}: the answer has more than {} pages",
            self.max_pages
        )))
    }

    pub(crate) fn ids(
        &self,
        segments: &[&str],
        resource_type: &str,
        link: &str,
        field: &str,
        max: usize,
    ) -> Result<Vec<String>, ConnectError> {
        self.pages(segments, resource_type, link, None, field, max)?
            .iter()
            .map(|i| {
                answer::id(i)
                    .map(str::to_string)
                    .ok_or_else(|| client::net(format!("{PRODUCT}: an item of `{field}` has no text `id`")))
            })
            .collect()
    }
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

/// The databases table's columns.
pub(crate) fn database_columns() -> Vec<RemoteColumn> {
    vec![col("id", RemoteType::Text), col("Collections", RemoteType::Table)]
}

/// A database's collections table's columns.
pub(crate) fn collection_columns() -> Vec<RemoteColumn> {
    vec![
        col("db_id", RemoteType::Text),
        col("id", RemoteType::Text),
        col("Documents", RemoteType::Table),
    ]
}

/// A collection's documents table's columns.
pub(crate) fn document_columns() -> Vec<RemoteColumn> {
    vec![col("Document", RemoteType::Record)]
}

fn databases(account: &Arc<Account>, max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let ids = account.ids(&["dbs"], "dbs", "", "Databases", max_rows)?;
    let rows = ids
        .into_iter()
        .map(|id| {
            let nested = RemoteValue::Rows(Lazy(Arc::new(Collections {
                account: Arc::clone(account),
                db: id.clone(),
            })));
            vec![RemoteValue::Text(id), nested]
        })
        .collect();
    Ok(RemoteRows {
        columns: database_columns(),
        rows,
    })
}

fn collections(account: &Arc<Account>, db: &str, max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let link = format!("dbs/{db}");
    let ids = account.ids(
        &["dbs", db, "colls"],
        "colls",
        &link,
        "DocumentCollections",
        max_rows,
    )?;
    let rows = ids
        .into_iter()
        .map(|id| {
            let nested = RemoteValue::Rows(Lazy(Arc::new(Documents {
                account: Arc::clone(account),
                db: db.to_string(),
                coll: id.clone(),
            })));
            vec![RemoteValue::Text(db.to_string()), RemoteValue::Text(id), nested]
        })
        .collect();
    Ok(RemoteRows {
        columns: collection_columns(),
        rows,
    })
}

fn documents(account: &Account, db: &str, coll: &str, max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let link = format!("dbs/{db}/colls/{coll}");
    let items = account.pages(
        &["dbs", db, "colls", coll, "docs"],
        "docs",
        &link,
        Some(ALL_DOCUMENTS),
        "Documents",
        max_rows,
    )?;
    let rows = items
        .into_iter()
        .map(|d| {
            answer::value(d)
                .map(|v| vec![v])
                .map_err(|m| ConnectError::new(ConnectErrorKind::DataSource, format!("{PRODUCT}: {m}")))
        })
        .collect::<Result<_, _>>()?;
    Ok(RemoteRows {
        columns: document_columns(),
        rows,
    })
}

/// A database's collections, read when used.
#[derive(Debug)]
struct Collections {
    account: Arc<Account>,
    db: String,
}

impl LazyRows for Collections {
    fn rows(&self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        collections(&self.account, &self.db, max_rows)
    }
}

/// A collection's documents, read when used.
#[derive(Debug)]
struct Documents {
    account: Arc<Account>,
    db: String,
    coll: String,
}

impl LazyRows for Documents {
    fn rows(&self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        documents(&self.account, &self.db, &self.coll, max_rows)
    }
}

/// One `DocumentDB.Contents` call: a table, read once.
pub(crate) struct Call {
    account: Arc<Account>,
    level: Level,
    rows: Option<RemoteRows>,
}

impl Call {
    pub(crate) fn new(account: Account, level: Level) -> Self {
        Self {
            account: Arc::new(account),
            level,
            rows: None,
        }
    }

    fn read(&mut self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if let Some(r) = &self.rows {
            if r.rows.len() > max_rows {
                return Err(limit_rows(max_rows));
            }
            return Ok(r.clone());
        }
        let r = match &self.level {
            Level::Databases => databases(&self.account, max_rows)?,
            Level::Collections(db) => collections(&self.account, db, max_rows)?,
            Level::Documents(db, coll) => documents(&self.account, db, coll, max_rows)?,
        };
        self.rows = Some(r.clone());
        Ok(r)
    }
}

impl Source for Call {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            "DocumentDB.Contents returns a table, not a navigation table",
        ))
    }

    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(match self.level {
            Level::Databases => database_columns(),
            Level::Collections(_) => collection_columns(),
            Level::Documents(..) => document_columns(),
        })
    }

    fn fetch(&mut self, _: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        self.read(max_rows)
    }

    fn root_is_table(&self) -> bool {
        true
    }
}
