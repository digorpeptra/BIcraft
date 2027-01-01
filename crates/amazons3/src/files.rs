//! The tables `AmazonS3.Storage` returns, and the bytes behind their `Content` (see the crate's
//! documentation and docs/formats/amazon-s3.md).
//!
//! - Buckets: the access key's buckets (`Name`, `Data`), paged by `ContinuationToken`
//!   (*ListBuckets*, `max-buckets=1000`); a bucket's `Data` is its top folder, reached in the
//!   bucket's own region (`BucketRegion`).
//! - A folder: one level of a bucket under a prefix, paged by `NextContinuationToken`
//!   (*ListObjectsV2*, `delimiter=/`): the common prefixes as folders, whose `Content` is the next
//!   level's table, then the objects, whose `Content` is read with one GET when it is used, at
//!   most the evaluator's byte cap. `Name` is the part after the folder's prefix, `Folder Path`
//!   the folder's URL with a trailing `/`. An object whose key is the prefix itself (a folder
//!   marker) is left out.
//!
//! Role: read path (import-mode)

use std::sync::{Arc, OnceLock};

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, Lazy, LazyContent, LazyRows, NavEntry, RemoteColumn, RemoteQuery,
    RemoteRows, RemoteType, RemoteValue, Source,
};
use bicraft_sigv4::AccessKey;

use crate::answer::{self, Object};
use crate::client::{self, Client, PRODUCT};
use crate::{CredentialProvider, Endpoint, Settings, Target};

/// ListBuckets' page size asked (AWS allows 1 to 10 000).
const BUCKETS_PAGE: &str = "1000";

/// What a call reads with, shared by its lazy values: the client and the source's credential.
pub(crate) struct Store {
    client: Client,
    provider: CredentialProvider,
    /// The source as credentials are keyed ([`crate::key`]).
    key: String,
    credential: OnceLock<Result<AccessKey, String>>,
    max_pages: usize,
    max_page_bytes: u64,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Store({})", self.key)
    }
}

fn limit_rows(max: usize) -> ConnectError {
    client::limit(format!("{PRODUCT}: more than {max} rows"))
}

fn listing_error(m: String, max: usize) -> ConnectError {
    if m.contains("more than") {
        limit_rows(max)
    } else {
        client::net(format!("{PRODUCT}: {m}"))
    }
}

impl Store {
    pub(crate) fn new(settings: &Settings, provider: CredentialProvider, key: String) -> Self {
        Self {
            client: Client::new(settings),
            provider,
            key,
            credential: OnceLock::new(),
            max_pages: settings.max_pages,
            max_page_bytes: settings.max_page_bytes,
        }
    }

    /// The source's access key, asked once.
    fn credential(&self) -> Result<&AccessKey, ConnectError> {
        self.credential
            .get_or_init(|| (self.provider)(&self.key))
            .as_ref()
            .map_err(|m| ConnectError::new(ConnectErrorKind::Credentials, m.clone()))
    }

    fn get(
        &self,
        endpoint: &Endpoint,
        path: &str,
        query: &[(&str, &str)],
        max_bytes: u64,
        shown: &str,
    ) -> Result<Vec<u8>, ConnectError> {
        self.client
            .get(self.credential()?, endpoint, path, query, max_bytes, shown)
    }

    /// The bytes of the object `key` of `target`, at most `max_bytes`.
    fn read(&self, target: &Target, key: &str, max_bytes: usize) -> Result<Vec<u8>, ConnectError> {
        let shown = format!("`{}`", target.url(key).chars().take(200).collect::<String>());
        let max = u64::try_from(max_bytes).unwrap_or(u64::MAX);
        self.get(&target.endpoint, &target.path(key), &[], max, &shown)
    }

    /// The buckets the listing endpoint gives, every page, at most `max`.
    fn buckets(&self, listing: &Endpoint, max: usize) -> Result<Vec<answer::Bucket>, ConnectError> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        let shown = format!("the bucket listing of {}", listing.origin());
        for _ in 0..self.max_pages {
            let mut q: Vec<(&str, &str)> = vec![("max-buckets", BUCKETS_PAGE)];
            if let Some(t) = &token {
                q.push(("continuation-token", t.as_str()));
            }
            let body = self.get(listing, "/", &q, self.max_page_bytes, &shown)?;
            let page = answer::read_buckets(&body, max.saturating_sub(out.len()))
                .map_err(|m| listing_error(m, max))?;
            out.extend(page.items);
            match page.next {
                Some(n) if token.as_deref() != Some(n.as_str()) => token = Some(n),
                Some(_) => {
                    return Err(client::net(format!(
                        "{PRODUCT}: the listing gave the same continuation token twice"
                    )));
                }
                None => return Ok(out),
            }
        }
        Err(client::limit(format!(
            "{PRODUCT}: the listing has more than {} pages",
            self.max_pages
        )))
    }

    /// One folder level of `target` under `prefix`: its folders' prefixes and its objects, every
    /// page, at most `max` together.
    fn level(
        &self,
        target: &Target,
        prefix: &str,
        max: usize,
    ) -> Result<(Vec<String>, Vec<Object>), ConnectError> {
        let mut folders = Vec::new();
        let mut objects = Vec::new();
        let mut token: Option<String> = None;
        let shown = format!("`{}`", target.url(prefix).chars().take(200).collect::<String>());
        let path = target.path("");
        for _ in 0..self.max_pages {
            let mut q: Vec<(&str, &str)> = vec![("list-type", "2"), ("delimiter", "/")];
            if !prefix.is_empty() {
                q.push(("prefix", prefix));
            }
            if let Some(t) = &token {
                q.push(("continuation-token", t.as_str()));
            }
            let body = self.get(&target.endpoint, &path, &q, self.max_page_bytes, &shown)?;
            let left = max.saturating_sub(folders.len().saturating_add(objects.len()));
            let page = answer::read_objects(&body, left).map_err(|m| listing_error(m, max))?;
            folders.extend(page.prefixes);
            objects.extend(page.objects);
            match page.next {
                Some(n) if token.as_deref() != Some(n.as_str()) => token = Some(n),
                Some(_) => {
                    return Err(client::net(format!(
                        "{PRODUCT}: the listing gave the same continuation token twice"
                    )));
                }
                None => return Ok((folders, objects)),
            }
        }
        Err(client::limit(format!(
            "{PRODUCT}: the listing has more than {} pages",
            self.max_pages
        )))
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

/// The columns of a folder table (`Folder.Contents`' shape): a folder's `Content` is a table, a
/// file's a binary.
fn folder_columns() -> Vec<RemoteColumn> {
    vec![
        col("Content", RemoteType::Any),
        col("Name", RemoteType::Text),
        col("Extension", RemoteType::Text),
        col("Date accessed", RemoteType::DateTime),
        col("Date modified", RemoteType::DateTime),
        col("Date created", RemoteType::DateTime),
        col("Attributes", RemoteType::Record),
        col("Folder Path", RemoteType::Text),
    ]
}

fn bucket_columns() -> Vec<RemoteColumn> {
    vec![col("Name", RemoteType::Text), col("Data", RemoteType::Table)]
}

/// The extension of a file name, lower case with its dot (`.csv`).
fn extension(name: &str) -> String {
    let last = name.rsplit('/').next().unwrap_or(name);
    match last.rfind('.') {
        Some(i) => last.get(i..).unwrap_or("").to_lowercase(),
        None => String::new(),
    }
}

/// One row of a folder table.
fn row(content: RemoteValue, name: &str, object: Option<&Object>, folder_path: &str) -> Vec<RemoteValue> {
    let folder = object.is_none();
    let attributes = RemoteValue::Record(vec![
        ("Content Type".into(), RemoteValue::Null),
        (
            "Kind".into(),
            RemoteValue::Text(if folder { "Folder" } else { "File" }.into()),
        ),
        (
            "Size".into(),
            object
                .and_then(|o| o.size)
                .map_or(RemoteValue::Null, RemoteValue::Int),
        ),
        ("Directory".into(), RemoteValue::Logical(folder)),
        (
            "Storage Class".into(),
            object
                .and_then(|o| o.storage_class.clone())
                .map_or(RemoteValue::Null, RemoteValue::Text),
        ),
    ]);
    vec![
        content,
        RemoteValue::Text(name.to_string()),
        RemoteValue::Text(if folder { String::new() } else { extension(name) }),
        RemoteValue::Null,
        answer::iso_date(object.and_then(|o| o.modified.as_deref())),
        RemoteValue::Null,
        attributes,
        RemoteValue::Text(folder_path.to_string()),
    ]
}

/// An object's bytes, read when its `Content` is used.
#[derive(Debug)]
struct ObjectContent {
    store: Arc<Store>,
    target: Arc<Target>,
    key: String,
}

impl LazyContent for ObjectContent {
    fn read(&self, max_bytes: usize) -> Result<Vec<u8>, ConnectError> {
        self.store.read(&self.target, &self.key, max_bytes)
    }
}

/// One folder level, listed when it is used.
#[derive(Debug)]
struct FolderRows {
    store: Arc<Store>,
    target: Arc<Target>,
    prefix: String,
}

impl LazyRows for FolderRows {
    fn rows(&self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let (folders, objects) = self.store.level(&self.target, &self.prefix, max_rows)?;
        let folder_path = self.target.url(&self.prefix);
        let mut rows = Vec::with_capacity(folders.len().saturating_add(objects.len()));
        for p in folders {
            let Some(name) = p
                .strip_prefix(&self.prefix)
                .filter(|n| !n.is_empty())
                .map(|n| n.strip_suffix('/').unwrap_or(n))
            else {
                continue;
            };
            let nested = RemoteValue::Rows(Lazy(Arc::new(FolderRows {
                store: Arc::clone(&self.store),
                target: Arc::clone(&self.target),
                prefix: p.clone(),
            })));
            rows.push(row(nested, name, None, &folder_path));
        }
        for o in &objects {
            let Some(name) = o.key.strip_prefix(&self.prefix).filter(|n| !n.is_empty()) else {
                continue;
            };
            let content = RemoteValue::Content(Lazy(Arc::new(ObjectContent {
                store: Arc::clone(&self.store),
                target: Arc::clone(&self.target),
                key: o.key.clone(),
            })));
            rows.push(row(content, name, Some(o), &folder_path));
        }
        Ok(RemoteRows {
            columns: folder_columns(),
            rows,
        })
    }
}

/// The buckets of a listing endpoint.
fn buckets(store: &Arc<Store>, listing: &Endpoint, max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let mut rows = Vec::new();
    for b in store.buckets(listing, max_rows)? {
        if !crate::listed_bucket(&b.name) {
            return Err(client::net(format!(
                "{PRODUCT}: the listing names a bucket `{}` that is not a bucket name",
                b.name.chars().take(80).collect::<String>()
            )));
        }
        let target = Target::listed(listing, &b.name, b.region.as_deref());
        rows.push(vec![
            RemoteValue::Text(b.name),
            RemoteValue::Rows(Lazy(Arc::new(FolderRows {
                store: Arc::clone(store),
                target: Arc::new(target),
                prefix: String::new(),
            }))),
        ]);
    }
    Ok(RemoteRows {
        columns: bucket_columns(),
        rows,
    })
}

#[derive(Debug)]
enum Kind {
    /// The buckets of the listing endpoint.
    Buckets(Endpoint),
    /// One folder of a bucket.
    Folder(Arc<Target>, String),
}

/// One `AmazonS3.Storage` call: a table (nothing folds into it).
pub(crate) struct Call {
    store: Arc<Store>,
    kind: Kind,
    rows: Option<RemoteRows>,
}

impl Call {
    pub(crate) fn buckets(store: Store, listing: Endpoint) -> Self {
        Self {
            store: Arc::new(store),
            kind: Kind::Buckets(listing),
            rows: None,
        }
    }

    pub(crate) fn folder(store: Store, target: Target, prefix: String) -> Self {
        Self {
            store: Arc::new(store),
            kind: Kind::Folder(Arc::new(target), prefix),
            rows: None,
        }
    }

    fn read(&mut self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if let Some(r) = &self.rows {
            return Ok(r.clone());
        }
        let r = match &self.kind {
            Kind::Buckets(listing) => buckets(&self.store, listing, max_rows)?,
            Kind::Folder(target, prefix) => FolderRows {
                store: Arc::clone(&self.store),
                target: Arc::clone(target),
                prefix: prefix.clone(),
            }
            .rows(max_rows)?,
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
            format!("{} returns a table", crate::FUNCTION),
        ))
    }

    /// The records and nested values of a listing, which a model load leaves out.
    fn structured(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        Ok(self
            .columns(path)?
            .into_iter()
            .filter(|c| matches!(c.ty, RemoteType::Record | RemoteType::Any))
            .map(|c| c.name)
            .collect())
    }

    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(match self.kind {
            Kind::Buckets(_) => bucket_columns(),
            Kind::Folder(..) => folder_columns(),
        })
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let r = self.read(max_rows)?;
        if r.rows.len() > max_rows {
            return Err(limit_rows(max_rows));
        }
        Ok(r.of_query(q))
    }

    fn root_is_table(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(extension("2024/Sales.CSV"), ".csv");
        assert_eq!(extension("a.b/noext"), "");
        let o = Object {
            key: "a/b.csv".into(),
            size: Some(3),
            ..Object::default()
        };
        let r = row(RemoteValue::Null, "b.csv", Some(&o), "u/");
        assert_eq!(r[2], RemoteValue::Text(".csv".into()));
        let r = row(RemoteValue::Null, "d.x", None, "u/");
        assert_eq!(r[2], RemoteValue::Text(String::new()));
    }
}
