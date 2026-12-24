//! The tables `AzureStorage.Blobs` and `AzureStorage.DataLake` return, and the bytes behind
//! their `Content` (see the crate's documentation and docs/formats/azure-storage.md).
//!
//! - Blobs: the account's containers (`Name`, `Data`), paged by `NextMarker` (*List
//!   Containers*); a container's `Data` lists its blobs, flat and paged (*List Blobs*), when it is
//!   used: `Name` is the blob's whole name (blob storage has no folders), `Folder Path` the
//!   container's URL with a trailing `/`. Directories of an account with a hierarchical namespace
//!   are left out.
//! - Data Lake: the files under the URL's folder, recursively, paged by `x-ms-continuation`
//!   (*Path - List*): `Name` is the file's name, `Folder Path` its folder's URL, `Date created`
//!   its `creationTime`; with `HierarchicalNavigation = true`, one folder level whose folders'
//!   `Content` is the next level's table.
//! - HDInsight: `HdInsight.Containers` and `HdInsight.Contents` list the containers as
//!   `AzureStorage.Blobs` does, `HdInsight.Files` one container's blobs.
//! - OneLake: `OneLake.Contents` lists the files under its path as `AzureStorage.DataLake` does
//!   (flat), the path's workspace as the filesystem.
//!
//! A file's `Content` is read with one GET when it is used, at most the evaluator's byte cap.
//!
//! Role: read path (import-mode)

use std::sync::{Arc, OnceLock};

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, Lazy, LazyContent, LazyRows, NavEntry, RemoteColumn, RemoteQuery,
    RemoteRows, RemoteType, RemoteValue, Source,
};

use crate::answer::{self, Blob, Container, DataLakePath};
use crate::client::{self, Answer, Client, PRODUCT};
use crate::{Credential, CredentialProvider, Endpoint, Settings};

/// The credentials a connector accepts (Microsoft Learn's connector pages, *Authentication
/// types supported*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Accepts {
    /// Azure Blob Storage and Data Lake Storage Gen2: every kind.
    Any,
    /// Azure Table Storage: the account key; a Microsoft Entra token (the connector page's
    /// limitations speak of Microsoft Entra authentication).
    Tables,
    /// Azure HDInsight (HDFS): anonymous access and the account key.
    HdInsight,
    /// OneLake Files: a Microsoft Entra token only.
    OneLake,
}

impl Accepts {
    /// Why `c` is refused, if it is.
    fn refuses(self, c: &Credential) -> Option<&'static str> {
        match (self, c) {
            (Accepts::Tables, Credential::Sas(_)) => Some(
                "Azure Table Storage: Microsoft Learn lists the account key for this connector; a shared access \
                 signature is not read by bicraft's (enter the account key, or sign in with an organizational account)",
            ),
            (Accepts::Tables, Credential::Anonymous) => Some(
                "Azure Table Storage: the Table service has no anonymous access; enter the account key \
                 (source.credentials {kind: azurestorage, account, key})",
            ),
            (Accepts::HdInsight, Credential::Sas(_) | Credential::Token(_)) => Some(
                "Azure HDInsight (HDFS): Microsoft Learn lists anonymous access and the account key for this \
                 connector; enter the storage account's key, or choose anonymous access (source.credentials {kind: \
                 azurestorage, account, authentication: key | anonymous})",
            ),
            (Accepts::OneLake, Credential::Key(_) | Credential::Sas(_) | Credential::Anonymous) => Some(
                "OneLake Files: Microsoft Learn lists Microsoft Entra ID only for this connector; sign in with an \
                 organizational account (source.sign_in {kind: azurestorage, account: onelake}) or enter an access \
                 token for Azure Storage (source.credentials {kind: azurestorage, account: onelake, authentication: \
                 token})",
            ),
            _ => None,
        }
    }
}

/// One account a call reads, shared by its lazy values.
pub(crate) struct Account {
    pub(crate) endpoint: Endpoint,
    pub(crate) client: Client,
    accepts: Accepts,
    provider: CredentialProvider,
    /// The account as credentials are keyed ([`crate::key`]).
    key: String,
    credential: OnceLock<Result<Credential, String>>,
    pub(crate) max_pages: usize,
    pub(crate) max_page_bytes: u64,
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
        table: bool,
        accepts: Accepts,
    ) -> Result<Self, ConnectError> {
        Ok(Self {
            client: Client::new(&endpoint, settings, table),
            endpoint,
            accepts,
            provider,
            key: crate::key(text),
            credential: OnceLock::new(),
            max_pages: settings.max_pages,
            max_page_bytes: settings.max_page_bytes,
        })
    }

    /// The account's credential, asked once, if this connector accepts its kind.
    pub(crate) fn credential(&self) -> Result<&Credential, ConnectError> {
        let c = self
            .credential
            .get_or_init(|| (self.provider)(&self.key))
            .as_ref()
            .map_err(|m| ConnectError::new(ConnectErrorKind::Credentials, m.clone()))?;
        match self.accepts.refuses(c) {
            Some(why) => Err(ConnectError::new(ConnectErrorKind::Credentials, why)),
            None => Ok(c),
        }
    }

    fn get(&self, segments: &[&str], query: &[(&str, &str)], max_bytes: u64) -> Result<Answer, ConnectError> {
        self.client.get(self.credential()?, segments, query, max_bytes)
    }

    /// The bytes of the blob or file at `segments` (container, then its path), at most
    /// `max_bytes`.
    pub(crate) fn read(&self, segments: &[String], max_bytes: usize) -> Result<Vec<u8>, ConnectError> {
        let s: Vec<&str> = segments.iter().map(String::as_str).collect();
        let max = u64::try_from(max_bytes).unwrap_or(u64::MAX);
        Ok(self.get(&s, &[], max)?.body)
    }

    /// The pages of a Blob listing (`NextMarker`), at most `max` items in all.
    fn marker_pages<T>(
        &self,
        segments: &[&str],
        query: &[(&str, &str)],
        max: usize,
        read: fn(&[u8], usize) -> Result<answer::Page<T>, String>,
    ) -> Result<Vec<T>, ConnectError> {
        let mut out = Vec::new();
        let mut marker: Option<String> = None;
        for _ in 0..self.max_pages {
            let mut q = query.to_vec();
            if let Some(m) = &marker {
                q.push(("marker", m.as_str()));
            }
            let a = self.get(segments, &q, self.max_page_bytes)?;
            let left = max.saturating_sub(out.len());
            let page = read(&a.body, left).map_err(|m| {
                if m.contains("more than") {
                    limit_rows(max)
                } else {
                    client::net(format!("{PRODUCT}: {m}"))
                }
            })?;
            out.extend(page.items);
            match page.next {
                Some(n) if marker.as_deref() != Some(n.as_str()) => marker = Some(n),
                Some(_) => {
                    return Err(client::net(format!(
                        "{PRODUCT}: the listing gave the same next marker twice"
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

    fn containers(&self, max: usize) -> Result<Vec<Container>, ConnectError> {
        self.marker_pages(&[], &[("comp", "list")], max, answer::read_containers)
    }

    fn blobs(&self, container: &str, max: usize) -> Result<Vec<Blob>, ConnectError> {
        self.marker_pages(
            &[container],
            &[("restype", "container"), ("comp", "list")],
            max,
            answer::read_blobs,
        )
    }

    /// The paths of a Data Lake filesystem under `directory` (`None`: its root), recursively or
    /// one level, paged by `x-ms-continuation`, at most `max` in all.
    fn paths(
        &self,
        filesystem: &str,
        directory: Option<&str>,
        recursive: bool,
        max: usize,
    ) -> Result<Vec<DataLakePath>, ConnectError> {
        let mut out = Vec::new();
        let mut continuation: Option<String> = None;
        for _ in 0..self.max_pages {
            let mut q: Vec<(&str, &str)> = vec![
                ("resource", "filesystem"),
                ("recursive", if recursive { "true" } else { "false" }),
            ];
            if let Some(d) = directory {
                q.push(("directory", d));
            }
            if let Some(c) = &continuation {
                q.push(("continuation", c.as_str()));
            }
            let a = self.get(&[filesystem], &q, self.max_page_bytes)?;
            let left = max.saturating_sub(out.len());
            let page = answer::read_paths(&a.body, left).map_err(|m| {
                if m.contains("more than") {
                    limit_rows(max)
                } else {
                    client::net(format!("{PRODUCT}: {m}"))
                }
            })?;
            out.extend(page);
            match a.continuation {
                Some(n) if continuation.as_deref() != Some(n.as_str()) => continuation = Some(n),
                Some(_) => {
                    return Err(client::net(format!(
                        "{PRODUCT}: the listing gave the same continuation twice"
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

/// The columns of a files table (`Folder.Files`' and `SharePoint.Files`' shape).
fn file_columns(content: RemoteType) -> Vec<RemoteColumn> {
    vec![
        col("Content", content),
        col("Name", RemoteType::Text),
        col("Extension", RemoteType::Text),
        col("Date accessed", RemoteType::DateTime),
        col("Date modified", RemoteType::DateTime),
        col("Date created", RemoteType::DateTime),
        col("Attributes", RemoteType::Record),
        col("Folder Path", RemoteType::Text),
    ]
}

fn container_columns() -> Vec<RemoteColumn> {
    vec![col("Name", RemoteType::Text), col("Data", RemoteType::Table)]
}

/// The extension of a file name, lower case with its dot (`.csv`); empty for a folder.
fn extension(name: &str, folder: bool) -> String {
    let last = name.rsplit('/').next().unwrap_or(name);
    match last.rfind('.') {
        Some(i) if !folder => last.get(i..).unwrap_or("").to_lowercase(),
        _ => String::new(),
    }
}

/// One row of a files table.
struct FileRow<'a> {
    content: RemoteValue,
    name: &'a str,
    folder: bool,
    size: Option<i64>,
    content_type: Option<&'a str>,
    modified: Option<&'a str>,
    created: Option<&'a str>,
    folder_path: String,
}

impl FileRow<'_> {
    fn values(self) -> Vec<RemoteValue> {
        let size = match (self.folder, self.size) {
            (false, Some(n)) => RemoteValue::Int(n),
            _ => RemoteValue::Null,
        };
        let attributes = RemoteValue::Record(vec![
            (
                "Content Type".into(),
                self.content_type
                    .map_or(RemoteValue::Null, |t| RemoteValue::Text(t.to_string())),
            ),
            (
                "Kind".into(),
                RemoteValue::Text(if self.folder { "Folder" } else { "File" }.into()),
            ),
            ("Size".into(), size),
            ("Directory".into(), RemoteValue::Logical(self.folder)),
        ]);
        vec![
            self.content,
            RemoteValue::Text(self.name.to_string()),
            RemoteValue::Text(extension(self.name, self.folder)),
            RemoteValue::Null,
            answer::http_date(self.modified),
            answer::http_date(self.created),
            attributes,
            RemoteValue::Text(self.folder_path),
        ]
    }
}

/// The bytes of a blob or file, read when its `Content` is used.
#[derive(Debug)]
struct FileContent {
    account: Arc<Account>,
    segments: Vec<String>,
}

impl LazyContent for FileContent {
    fn read(&self, max_bytes: usize) -> Result<Vec<u8>, ConnectError> {
        self.account.read(&self.segments, max_bytes)
    }
}

fn content(account: &Arc<Account>, segments: Vec<String>) -> RemoteValue {
    RemoteValue::Content(Lazy(Arc::new(FileContent {
        account: Arc::clone(account),
        segments,
    })))
}

/// The blobs of a container, listed when its `Data` is used.
#[derive(Debug)]
struct ContainerRows {
    account: Arc<Account>,
    container: String,
}

impl LazyRows for ContainerRows {
    fn rows(&self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let blobs = self.account.blobs(&self.container, max_rows)?;
        let folder_path = format!("{}/", self.account.endpoint.url_of(&[&self.container]));
        let rows = blobs
            .iter()
            .filter(|b| !b.directory)
            .map(|b| {
                FileRow {
                    content: content(&self.account, vec![self.container.clone(), b.name.clone()]),
                    name: &b.name,
                    folder: false,
                    size: b.size,
                    content_type: b.content_type.as_deref(),
                    modified: b.modified.as_deref(),
                    created: b.created.as_deref(),
                    folder_path: folder_path.clone(),
                }
                .values()
            })
            .collect();
        Ok(RemoteRows {
            columns: file_columns(RemoteType::Binary),
            rows,
        })
    }
}

/// The containers of an account.
fn containers(account: &Arc<Account>, max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let rows = account
        .containers(max_rows)?
        .into_iter()
        .map(|c| {
            vec![
                RemoteValue::Text(c.name.clone()),
                RemoteValue::Rows(Lazy(Arc::new(ContainerRows {
                    account: Arc::clone(account),
                    container: c.name,
                }))),
            ]
        })
        .collect();
    Ok(RemoteRows {
        columns: container_columns(),
        rows,
    })
}

/// A path's folder and name (`a/b/c.csv` → `a/b`, `c.csv`).
fn split_path(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(i) => (path.get(..i).unwrap_or(""), path.get(i + 1..).unwrap_or(path)),
        None => ("", path),
    }
}

/// The URL of a Data Lake folder, with a trailing `/`.
fn folder_url(account: &Account, filesystem: &str, folder: &str) -> String {
    let mut segments = vec![filesystem];
    segments.extend(folder.split('/').filter(|s| !s.is_empty()));
    format!("{}/", account.endpoint.url_of(&segments))
}

fn path_segments(filesystem: &str, path: &str) -> Vec<String> {
    std::iter::once(filesystem)
        .chain(path.split('/').filter(|s| !s.is_empty()))
        .map(str::to_string)
        .collect()
}

/// One row of a Data Lake listing.
fn path_row(
    account: &Arc<Account>,
    filesystem: &str,
    p: &DataLakePath,
    content: RemoteValue,
) -> Vec<RemoteValue> {
    let (folder, name) = split_path(&p.name);
    FileRow {
        content,
        name,
        folder: p.directory,
        size: p.size,
        content_type: None,
        modified: p.modified.as_deref(),
        created: p.created.as_deref(),
        folder_path: folder_url(account, filesystem, folder),
    }
    .values()
}

/// The files under a Data Lake folder, recursively (`HierarchicalNavigation = false`).
fn data_lake_files(
    account: &Arc<Account>,
    filesystem: &str,
    directory: Option<&str>,
    max_rows: usize,
) -> Result<RemoteRows, ConnectError> {
    let paths = account.paths(filesystem, directory, true, max_rows)?;
    let rows = paths
        .iter()
        .filter(|p| !p.directory)
        .map(|p| {
            path_row(
                account,
                filesystem,
                p,
                content(account, path_segments(filesystem, &p.name)),
            )
        })
        .collect();
    Ok(RemoteRows {
        columns: file_columns(RemoteType::Binary),
        rows,
    })
}

/// One level of a Data Lake folder, its folders first (`HierarchicalNavigation = true`); a
/// folder's `Content` is its own level, read when used.
#[derive(Debug)]
struct FolderRows {
    account: Arc<Account>,
    filesystem: String,
    directory: Option<String>,
}

impl LazyRows for FolderRows {
    fn rows(&self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let paths = self
            .account
            .paths(&self.filesystem, self.directory.as_deref(), false, max_rows)?;
        let (folders, files): (Vec<_>, Vec<_>) = paths.iter().partition(|p| p.directory);
        let mut rows = Vec::with_capacity(paths.len());
        for p in folders {
            let nested = RemoteValue::Rows(Lazy(Arc::new(FolderRows {
                account: Arc::clone(&self.account),
                filesystem: self.filesystem.clone(),
                directory: Some(p.name.clone()),
            })));
            rows.push(path_row(&self.account, &self.filesystem, p, nested));
        }
        for p in files {
            let c = content(&self.account, path_segments(&self.filesystem, &p.name));
            rows.push(path_row(&self.account, &self.filesystem, p, c));
        }
        Ok(RemoteRows {
            columns: file_columns(RemoteType::Any),
            rows,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Blobs,
    /// One container's blobs (`HdInsight.Files`).
    Container(String),
    DataLake {
        hierarchical: bool,
    },
}

/// One `AzureStorage.Blobs`, `AzureStorage.DataLake`, `HdInsight.*` or `OneLake.Contents` call:
/// a table (nothing folds into it).
pub(crate) struct Call {
    account: Arc<Account>,
    function: &'static str,
    kind: Kind,
    rows: Option<RemoteRows>,
}

impl Call {
    /// The containers (`AzureStorage.Blobs`, `HdInsight.Containers`, `HdInsight.Contents`).
    pub(crate) fn blobs(account: Account, function: &'static str) -> Self {
        Self {
            account: Arc::new(account),
            function,
            kind: Kind::Blobs,
            rows: None,
        }
    }

    /// One container's blobs (`HdInsight.Files`).
    pub(crate) fn container(account: Account, function: &'static str, container: String) -> Self {
        Self {
            account: Arc::new(account),
            function,
            kind: Kind::Container(container),
            rows: None,
        }
    }

    /// The files under a Data Lake folder (`AzureStorage.DataLake`, `OneLake.Contents`).
    pub(crate) fn data_lake(account: Account, function: &'static str, hierarchical: bool) -> Self {
        Self {
            account: Arc::new(account),
            function,
            kind: Kind::DataLake { hierarchical },
            rows: None,
        }
    }

    fn function(&self) -> &'static str {
        self.function
    }

    fn read(&mut self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if let Some(r) = &self.rows {
            return Ok(r.clone());
        }
        let r = match &self.kind {
            Kind::Blobs => containers(&self.account, max_rows)?,
            Kind::Container(c) => ContainerRows {
                account: Arc::clone(&self.account),
                container: c.clone(),
            }
            .rows(max_rows)?,
            Kind::DataLake { hierarchical } => {
                let hierarchical = *hierarchical;
                let segments = &self.account.endpoint.segments;
                let filesystem = segments.first().cloned().unwrap_or_default();
                let folder = segments.get(1..).unwrap_or(&[]).join("/");
                let directory = (!folder.is_empty()).then_some(folder);
                if hierarchical {
                    FolderRows {
                        account: Arc::clone(&self.account),
                        filesystem,
                        directory,
                    }
                    .rows(max_rows)?
                } else {
                    data_lake_files(&self.account, &filesystem, directory.as_deref(), max_rows)?
                }
            }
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
            format!("{} returns a table", self.function()),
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
            Kind::Blobs => container_columns(),
            Kind::Container(_) => file_columns(RemoteType::Binary),
            Kind::DataLake { hierarchical: false } => file_columns(RemoteType::Binary),
            Kind::DataLake { hierarchical: true } => file_columns(RemoteType::Any),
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
        assert_eq!(extension("2024/Sales.CSV", false), ".csv");
        assert_eq!(extension("a.b/noext", false), "");
        assert_eq!(extension("dir.d", true), "");
        assert_eq!(split_path("a/b/c.csv"), ("a/b", "c.csv"));
        assert_eq!(split_path("c.csv"), ("", "c.csv"));
        assert_eq!(path_segments("fs", "a//b"), ["fs", "a", "b"]);
    }
}
