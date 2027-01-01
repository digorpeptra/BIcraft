//! `Hdfs.Files` and `Hdfs.Contents` over the WebHDFS REST API of a Hadoop name node
//! (`http[s]://host:port/webhdfs/v1/<path>?op=…`, JSON), with the credential stored for the URL
//! (anonymous when none is: a cluster without security takes the request as its default web
//! user).
//! Role: load connector
//!
//! What the functions return follows Microsoft Learn (*Hdfs.Files*, *Hdfs.Contents*): a row per
//! file found at the folder URL and its subfolders (`Hdfs.Files`), or per folder and file found
//! at the folder URL (`Hdfs.Contents`), each with its properties and its content. The columns
//! are those of `Folder.Files` and `SharePoint.Files`, so `Content` combines the same way:
//! `Content` (read only when used: `op=OPEN`, following the name node's redirect to a data node),
//! `Name`, `Extension`, `Date accessed`, `Date modified` (UTC, from the listing's milliseconds since
//! 1970), `Date created` (null: HDFS keeps no creation time), `Attributes` (`Kind`, `Size`,
//! `Directory`) and `Folder Path` (the folder's URL, ending with `/`).
//!
//! The listing is `op=LISTSTATUS` (Apache Hadoop, *WebHDFS REST API*), one request per folder,
//! subfolders followed at most [`MAX_DEPTH`] deep and at most `Settings::max_pages` folders. A
//! redirect is followed only to the same scheme, at most `Settings::max_redirects` times. See
//! docs/formats/hdfs.md.

use std::sync::Arc;

use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, Lazy, LazyContent, LazyRows, NavEntry, RemoteColumn, RemoteQuery,
    RemoteRows, RemoteType, RemoteValue, Source,
};
use serde_json::Value;

use crate::http::{self, Client, Request, source, unsupported};

/// Deepest folder nesting `Hdfs.Files` follows.
pub const MAX_DEPTH: usize = 64;
/// The REST API's path prefix.
const PREFIX: &str = "/webhdfs/v1";

/// Which function a call is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Function {
    Files,
    Contents,
}

impl Function {
    pub fn of(name: &str) -> Option<Self> {
        Some(match name {
            "Hdfs.Files" => Function::Files,
            "Hdfs.Contents" => Function::Contents,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Function::Files => "Hdfs.Files",
            Function::Contents => "Hdfs.Contents",
        }
    }
}

/// A call's checked arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub function: Function,
    /// `scheme://host[:port]` as written.
    pub origin: String,
    /// The folder's HDFS path: `/`, or `/a/b` without a trailing `/`, percent-decoded.
    pub path: String,
}

/// Checks a call's arguments: `Hdfs.Files(url)` or `Hdfs.Contents(url)`, `url` the name node's
/// `http` or `https` address and the folder's path (`/webhdfs/v1` in it is allowed).
pub fn options(function: &str, args: &[Arg]) -> Result<Options, ConnectError> {
    let Some(f) = Function::of(function) else {
        return Err(unsupported(format!("`{function}` is not an HDFS function")));
    };
    let name = f.name();
    let url = match args.first() {
        Some(Arg::Text(u)) => u.trim().to_string(),
        _ => return Err(unsupported(format!("{name}: the folder URL must be text"))),
    };
    if args.len() > 1 {
        return Err(unsupported(format!("{name} takes one argument, the folder URL")));
    }
    let lower = url.to_ascii_lowercase();
    if ["hdfs://", "webhdfs://", "swebhdfs://"]
        .iter()
        .any(|s| lower.starts_with(s))
    {
        return Err(unsupported(format!(
            "{name}: bicraft reads HDFS through the name node's WebHDFS REST API: give its http or \
             https address and the folder (http://host:9870/folder), not `{}`",
            http::clip(&url)
        )));
    }
    http::check_url(&url)?;
    if url.contains(['?', '#']) {
        return Err(unsupported(format!(
            "{name}: the folder URL can't contain a query string or fragment"
        )));
    }
    let (scheme, rest) = url.split_once("://").unwrap_or(("http", &url));
    let (host, path) = match rest.find('/') {
        Some(i) => (rest.get(..i).unwrap_or(rest), rest.get(i..).unwrap_or("")),
        None => (rest, ""),
    };
    let path = path
        .strip_prefix(PREFIX)
        .filter(|p| p.is_empty() || p.starts_with('/'))
        .unwrap_or(path);
    let mut segments = Vec::new();
    for s in path.split('/').filter(|s| !s.is_empty()) {
        let s = http::decode_component(s);
        if s == "." || s == ".." {
            return Err(unsupported(format!(
                "{name}: the folder URL can't hold `.` or `..`"
            )));
        }
        segments.push(s);
    }
    Ok(Options {
        function: f,
        origin: format!("{scheme}://{host}"),
        path: format!("/{}", segments.join("/")),
    })
}

/// One entry of a folder listing (a `FileStatus` of `op=LISTSTATUS`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// `pathSuffix`: the entry's name in its folder.
    pub name: String,
    pub directory: bool,
    /// `length`, in bytes (0 for a folder).
    pub length: Option<i64>,
    /// `modificationTime`, in milliseconds since 1970-01-01 UTC.
    pub modified: Option<i64>,
    /// `accessTime`, in milliseconds since 1970-01-01 UTC.
    pub accessed: Option<i64>,
}

/// The entries of an `op=LISTSTATUS` answer (`{"FileStatuses": {"FileStatus": [...]}}`), files
/// and folders only (symbolic links and other kinds left out). An entry with an empty name is
/// the answer for a file, not a folder; a name holding `/` or being `.` or `..` is refused.
pub fn statuses(body: &[u8]) -> Result<Vec<Status>, String> {
    let v: Value = serde_json::from_slice(body).map_err(|e| format!("the listing is not JSON: {e}"))?;
    let list = v
        .pointer("/FileStatuses/FileStatus")
        .and_then(Value::as_array)
        .ok_or("the listing has no FileStatuses")?;
    let mut out = Vec::with_capacity(list.len());
    for s in list {
        let directory = match s.get("type").and_then(Value::as_str) {
            Some("FILE") => false,
            Some("DIRECTORY") => true,
            _ => continue,
        };
        let name = s.get("pathSuffix").and_then(Value::as_str).unwrap_or("");
        if name.is_empty() {
            return Err("the URL names a file, not a folder".into());
        }
        if name.contains(['/', '\0']) || name == "." || name == ".." {
            return Err(format!("the listing names an entry `{}`", http::clip(name)));
        }
        out.push(Status {
            name: name.to_string(),
            directory,
            length: s.get("length").and_then(Value::as_i64),
            modified: s.get("modificationTime").and_then(Value::as_i64),
            accessed: s.get("accessTime").and_then(Value::as_i64),
        });
    }
    Ok(out)
}

/// The message of a WebHDFS error body (`RemoteException.message`).
fn error_message(body: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let e = v.get("RemoteException")?;
    let message = e.get("message").and_then(Value::as_str)?;
    Some(match e.get("exception").and_then(Value::as_str) {
        Some(x) => http::clip(&format!("{x}: {message}")),
        None => http::clip(message),
    })
}

/// Milliseconds since 1970-01-01 UTC as a datetime (`None` and 0, which HDFS writes when it
/// keeps no time, are null).
fn datetime(ms: Option<i64>) -> RemoteValue {
    let Some(ms) = ms.filter(|m| *m > 0) else {
        return RemoteValue::Null;
    };
    let (y, m, d) = bicraft_locale::calendar::civil_from_days(ms.div_euclid(86_400_000));
    match (
        i32::try_from(y),
        u8::try_from(m),
        u8::try_from(d),
        u32::try_from(ms.rem_euclid(86_400_000)),
    ) {
        (Ok(year), Ok(month), Ok(day), Ok(millis)) => RemoteValue::DateTime {
            year,
            month,
            day,
            millis,
        },
        _ => RemoteValue::Null,
    }
}

fn extension(name: &str, folder: bool) -> String {
    if folder {
        return String::new();
    }
    match name.rfind('.') {
        Some(i) => name.get(i..).unwrap_or("").to_lowercase(),
        None => String::new(),
    }
}

/// The name node a call reads, shared by its lazy values.
struct Node {
    client: Arc<Client>,
    origin: String,
    name: &'static str,
}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Node({})", self.origin)
    }
}

/// `child` under the folder `path`.
fn child(path: &str, name: &str) -> String {
    if path == "/" {
        format!("/{name}")
    } else {
        format!("{path}/{name}")
    }
}

impl Node {
    /// The REST URL of `path` with operation `op`.
    fn url(&self, path: &str, op: &str) -> String {
        http::with_query(
            // (a name's own `%` is no escape: the path is decoded)
            &http::join_path(&format!("{}{PREFIX}/", self.origin), &path.replace('%', "%25")),
            &[("op".into(), op.into())],
        )
    }

    fn check(&self, r: &http::Response, url: &str) -> Result<(), ConnectError> {
        if (200..300).contains(&r.status) {
            return Ok(());
        }
        let message = error_message(&r.body)
            .map(|m| format!(": {m}"))
            .unwrap_or_default();
        let text = format!(
            "{}: {} answered {} {}{message}",
            self.name,
            http::clip(url),
            r.status,
            r.reason
        );
        if matches!(r.status, 401 | 403 | 407) {
            return Err(ConnectError::new(
                ConnectErrorKind::Credentials,
                format!(
                    "{text}. bicraft signs in to a name node without Kerberos only: anonymously, or \
                     with the credential of Data source settings (source.credentials {{kind: web}})"
                ),
            ));
        }
        Err(source(text))
    }

    /// The files and folders of the folder `path`.
    fn list(&self, path: &str) -> Result<Vec<Status>, ConnectError> {
        let url = self.url(path, "LISTSTATUS");
        let r = Request {
            url: url.clone(),
            headers: vec![("Accept".into(), "application/json".into())],
            ..Request::default()
        };
        let resp = self.client.send(&r, usize::MAX, false)?;
        self.check(&resp, &url)?;
        statuses(&resp.body).map_err(|e| source(format!("{}: {}: {e}", self.name, http::clip(&url))))
    }

    /// The bytes of the file `path`: `op=OPEN`, then the data node the name node redirects to,
    /// on the same scheme only.
    fn open(&self, path: &str, max_bytes: usize) -> Result<Vec<u8>, ConnectError> {
        let first = self.url(path, "OPEN");
        let scheme = |u: &str| u.split("://").next().unwrap_or("").to_ascii_lowercase();
        let mut url = first.clone();
        let mut hops = 0u32;
        loop {
            let r = Request {
                url: url.clone(),
                ..Request::default()
            };
            let (status, location, resp) = self.client.send_hop(&r, max_bytes)?;
            match location {
                Some(loc) if matches!(status, 301 | 302 | 303 | 307 | 308) => {
                    hops = hops.saturating_add(1);
                    let max = self.client.settings().max_redirects;
                    if hops > max {
                        return Err(http::net(format!(
                            "{}: {} redirected more than {max} times",
                            self.name,
                            http::clip(&first)
                        )));
                    }
                    let next = http::resolve(&url, &loc);
                    if scheme(&next) != scheme(&first) {
                        return Err(http::net(format!(
                            "{}: the name node redirected {} to `{}`, another scheme; bicraft follows a \
                             redirect on the same scheme only",
                            self.name,
                            http::clip(&first),
                            http::clip(&next)
                        )));
                    }
                    http::check_url(&next)?;
                    url = next;
                }
                _ => {
                    self.check(&resp, &url)?;
                    return Ok(resp.body.to_vec());
                }
            }
        }
    }

    /// The `Folder Path` of the entries of the folder `path`.
    fn folder_path(&self, path: &str) -> String {
        if path == "/" {
            format!("{}/", self.origin)
        } else {
            format!("{}{path}/", self.origin)
        }
    }
}

fn file_columns(content: RemoteType) -> Vec<RemoteColumn> {
    let col = |name: &str, ty| RemoteColumn {
        name: name.into(),
        ty,
        comparable: false,
        padded_text: false,
        binary_collation: None,
    };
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

/// The bytes of a file, read when its `Content` is used.
#[derive(Debug)]
struct FileContent {
    node: Arc<Node>,
    path: String,
}

impl LazyContent for FileContent {
    fn read(&self, max_bytes: usize) -> Result<Vec<u8>, ConnectError> {
        self.node.open(&self.path, max_bytes)
    }
}

/// A folder's contents, read when its `Content` is used (`Hdfs.Contents`).
#[derive(Debug)]
struct FolderRows {
    node: Arc<Node>,
    path: String,
}

impl LazyRows for FolderRows {
    fn rows(&self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let list = self.node.list(&self.path)?;
        if list.len() > max_rows {
            return Err(limit_rows(self.node.name, max_rows));
        }
        let mut rows = Vec::with_capacity(list.len());
        // folders first, then files, as `SharePoint.Contents`
        for s in list.iter().filter(|s| s.directory) {
            let nested = RemoteValue::Rows(Lazy(Arc::new(FolderRows {
                node: Arc::clone(&self.node),
                path: child(&self.path, &s.name),
            })));
            rows.push(row(&self.node, &self.path, s, nested));
        }
        for s in list.iter().filter(|s| !s.directory) {
            rows.push(file_row(&self.node, &self.path, s));
        }
        Ok(RemoteRows {
            columns: file_columns(RemoteType::Any),
            rows,
        })
    }
}

fn limit_rows(name: &str, max: usize) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Limit, format!("{name}: more than {max} rows"))
}

fn row(node: &Node, folder: &str, s: &Status, content: RemoteValue) -> Vec<RemoteValue> {
    let kind = if s.directory { "Folder" } else { "File" };
    let size = match (s.directory, s.length) {
        (false, Some(n)) => RemoteValue::Int(n),
        _ => RemoteValue::Null,
    };
    let attributes = RemoteValue::Record(vec![
        ("Kind".into(), RemoteValue::Text(kind.into())),
        ("Size".into(), size),
        ("Directory".into(), RemoteValue::Logical(s.directory)),
    ]);
    vec![
        content,
        RemoteValue::Text(s.name.clone()),
        RemoteValue::Text(extension(&s.name, s.directory)),
        datetime(s.accessed),
        datetime(s.modified),
        RemoteValue::Null,
        attributes,
        RemoteValue::Text(node.folder_path(folder)),
    ]
}

fn file_row(node: &Arc<Node>, folder: &str, s: &Status) -> Vec<RemoteValue> {
    let content = RemoteValue::Content(Lazy(Arc::new(FileContent {
        node: Arc::clone(node),
        path: child(folder, &s.name),
    })));
    row(node, folder, s, content)
}

/// `Hdfs.Files`: every file under the folder, depth first, a folder's files before its
/// subfolders.
fn all_files(node: &Arc<Node>, root: &str, max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let mut rows = Vec::new();
    let mut requests = 0usize;
    let max_folders = node.client.settings().max_pages;
    let mut stack = vec![(root.to_string(), 0usize)];
    while let Some((folder, depth)) = stack.pop() {
        requests = requests.saturating_add(1);
        if requests > max_folders {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("Hdfs.Files: the folder holds more than {max_folders} folders"),
            ));
        }
        let list = node.list(&folder)?;
        for s in list.iter().filter(|s| !s.directory) {
            rows.push(file_row(node, &folder, s));
            if rows.len() > max_rows {
                return Err(limit_rows("Hdfs.Files", max_rows));
            }
        }
        let subfolders: Vec<&Status> = list.iter().filter(|s| s.directory).collect();
        if !subfolders.is_empty() && depth >= MAX_DEPTH {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("Hdfs.Files: folders nest deeper than {MAX_DEPTH}"),
            ));
        }
        for s in subfolders.into_iter().rev() {
            stack.push((child(&folder, &s.name), depth.saturating_add(1)));
        }
    }
    Ok(RemoteRows {
        columns: file_columns(RemoteType::Binary),
        rows,
    })
}

/// One HDFS call: a table (nothing folds into it).
pub struct Call {
    node: Arc<Node>,
    opts: Options,
    rows: Option<RemoteRows>,
}

impl Call {
    pub fn open(client: Arc<Client>, opts: Options) -> Self {
        Self {
            node: Arc::new(Node {
                client,
                origin: opts.origin.clone(),
                name: opts.function.name(),
            }),
            opts,
            rows: None,
        }
    }

    fn read(&mut self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if let Some(r) = &self.rows {
            return Ok(r.clone());
        }
        let r = match self.opts.function {
            Function::Files => all_files(&self.node, &self.opts.path, max_rows)?,
            Function::Contents => FolderRows {
                node: Arc::clone(&self.node),
                path: self.opts.path.clone(),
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
        Err(unsupported(format!(
            "{} returns a table",
            self.opts.function.name()
        )))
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
        Ok(match self.opts.function {
            Function::Files => file_columns(RemoteType::Binary),
            Function::Contents => file_columns(RemoteType::Any),
        })
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let r = self.read(max_rows)?;
        if r.rows.len() > max_rows {
            return Err(limit_rows(self.opts.function.name(), max_rows));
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
    fn checked_options() {
        let t = |s: &str| vec![Arg::Text(s.into())];
        let o = options("Hdfs.Files", &t("http://nn.example.com:9870/data/sales%202024/")).unwrap();
        assert_eq!(o.origin, "http://nn.example.com:9870");
        assert_eq!(o.path, "/data/sales 2024");
        let o = options("Hdfs.Contents", &t("https://nn:9871/webhdfs/v1/x")).unwrap();
        assert_eq!((o.origin.as_str(), o.path.as_str()), ("https://nn:9871", "/x"));
        assert_eq!(options("Hdfs.Files", &t("http://nn:9870")).unwrap().path, "/");
        for bad in [
            t("hdfs://nn:8020/data"),
            t("webhdfs://nn:9870/data"),
            t("ftp://nn/data"),
            t("http://nn:9870/data?op=OPEN"),
            t("http://nn:9870/a/../b"),
            vec![Arg::Number(1.0)],
            vec![Arg::Text("http://nn/x".into()), Arg::Null],
        ] {
            assert!(options("Hdfs.Files", &bad).is_err(), "{bad:?}");
        }
        assert!(options("Hdfs.Other", &t("http://nn/x")).is_err());
    }

    #[test]
    fn listings_and_values() {
        let body = br#"{"FileStatuses":{"FileStatus":[
            {"pathSuffix":"a.csv","type":"FILE","length":12,"modificationTime":1320171722771,"accessTime":0},
            {"pathSuffix":"sub","type":"DIRECTORY","length":0,"modificationTime":1320171722771},
            {"pathSuffix":"ln","type":"SYMLINK"}
        ]}}"#;
        let s = statuses(body).unwrap();
        assert_eq!(s.len(), 2);
        assert!(!s[0].directory && s[1].directory);
        assert_eq!(datetime(s[0].accessed), RemoteValue::Null);
        assert_eq!(
            datetime(s[0].modified),
            RemoteValue::DateTime {
                year: 2011,
                month: 11,
                day: 1,
                millis: 66_122_771
            }
        );
        // a file's own listing, or names that would leave the folder, are refused
        for bad in [
            r#"{"FileStatuses":{"FileStatus":[{"pathSuffix":"","type":"FILE"}]}}"#,
            r#"{"FileStatuses":{"FileStatus":[{"pathSuffix":"..","type":"DIRECTORY"}]}}"#,
            r#"{"FileStatuses":{"FileStatus":[{"pathSuffix":"a/b","type":"FILE"}]}}"#,
            r#"{"FileStatuses":{}}"#,
            "not json",
        ] {
            assert!(statuses(bad.as_bytes()).is_err(), "{bad}");
        }
        assert_eq!(
            error_message(br#"{"RemoteException":{"exception":"FileNotFoundException","message":"File /x does not exist."}}"#)
                .as_deref(),
            Some("FileNotFoundException: File /x does not exist.")
        );
        assert_eq!(child("/", "a"), "/a");
        assert_eq!(child("/a", "b"), "/a/b");
    }
}
