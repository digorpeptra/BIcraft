//! The navigation table and tables of `DeltaSharing.Contents(host [, options])` (see the crate's
//! documentation and docs/formats/delta-sharing.md):
//!
//! - the server's shares (`Kind = "Share"`), each a navigation table of its schemas
//!   (`Kind = "Schema"`), each of its tables (`Kind = "Table"`), navigated by `Name` and `Kind`;
//!   each listing is read every page (`pageToken`), bounded in pages, items and bytes, a page
//!   token that repeats refused;
//! - a table's columns: its metadata (`GET …/metadata`), the Delta schema in order, each type
//!   mapped by [`crate::values`] (a type BIcraft does not read refuses the table, naming the
//!   column and the type);
//! - a table's rows: its query (`POST …/query`, `{"limitHint": n}`, n the row limit, or a smaller
//!   `Table.FirstN` with no filter before it), then each file the answer lists, fetched from its
//!   pre-signed URL without the token and read by `bicraft-parquet`, until the row limit; a
//!   column missing from a file is null there, a column of another type than the schema's is a
//!   source error, and a partition column takes the file's partition value.
//!
//! Filters, sorts and aggregates are not sent to the server (no predicate hints): no column is
//! marked comparable, so the evaluator keeps them, but for null tests, which run here.
//!
//! Role: read table (import-mode)

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, NavEntry, RemoteColumn, RemoteQuery, RemoteRows, RemoteValue, Source,
};

use crate::answer::{self, AnswerError, Metadata};
use crate::client::{self, Client, PRODUCT};
use crate::{CredentialProvider, Server, Settings, Token, values};

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message.into())
}

fn source_error(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::DataSource, message.into())
}

/// An answer error as a connector error: a refused feature, a malformed answer (a failure of the
/// service) or a bound.
fn answer_error(e: AnswerError, shown: &str) -> ConnectError {
    match e {
        AnswerError::Unsupported(m) => unsupported(format!("{PRODUCT}: {shown}: {m}")),
        AnswerError::Malformed(m) => client::net(format!("{PRODUCT}: {shown}: {m}")),
        AnswerError::Limit(m) => client::limit(format!("{PRODUCT}: {shown}: {m}")),
    }
}

/// A pre-signed URL as errors show it: without its query string, which holds its signature.
fn shown_url(url: &str) -> String {
    url.split(['?', '#'])
        .next()
        .unwrap_or("")
        .chars()
        .take(200)
        .collect()
}

/// What a call reads with: the client, the server and its token.
pub(crate) struct Store {
    client: Client,
    server: Server,
    provider: CredentialProvider,
    credential: OnceLock<Result<Token, String>>,
    settings: Settings,
}

impl Store {
    pub(crate) fn new(settings: &Settings, provider: CredentialProvider, server: Server) -> Self {
        Self {
            client: Client::new(settings),
            server,
            provider,
            credential: OnceLock::new(),
            settings: settings.clone(),
        }
    }

    /// The server's token, asked once.
    fn token(&self) -> Result<&Token, ConnectError> {
        self.credential
            .get_or_init(|| (self.provider)(&self.server.base))
            .as_ref()
            .map_err(|m| ConnectError::new(ConnectErrorKind::Credentials, m.clone()))
    }

    /// The URL of `segments` under the server's prefix.
    fn url(&self, segments: &[&str]) -> String {
        let mut u = self.server.base.clone();
        for s in segments {
            u.push('/');
            u.push_str(&bicraft_env::encode::url_part(s));
        }
        u
    }

    /// The names of a listing at `segments`, every page, at most the settings' items.
    fn list(&self, segments: &[&str], shown: &str) -> Result<Vec<String>, ConnectError> {
        let token = self.token()?;
        let max = self.settings.max_items;
        let base = self.url(segments);
        let mut out = Vec::new();
        let mut page_token: Option<String> = None;
        for _ in 0..self.settings.max_pages {
            let url = match &page_token {
                Some(t) => format!("{base}?pageToken={}", bicraft_env::encode::url_part(t)),
                None => base.clone(),
            };
            let body = self
                .client
                .get(token, &url, self.settings.max_page_bytes, shown)?;
            let page = answer::read_list(&body.bytes, max.saturating_sub(out.len()))
                .map_err(|e| answer_error(e, shown))?;
            out.extend(page.names);
            match page.next {
                Some(n) if page_token.as_deref() != Some(n.as_str()) => page_token = Some(n),
                Some(_) => {
                    return Err(client::net(format!(
                        "{PRODUCT}: the listing of {shown} gave the same page token twice"
                    )));
                }
                None => return Ok(out),
            }
        }
        Err(client::limit(format!(
            "{PRODUCT}: the listing of {shown} has more than {} pages",
            self.settings.max_pages
        )))
    }

    /// A table's metadata (`GET …/metadata`).
    fn metadata(&self, share: &str, schema: &str, table: &str) -> Result<Metadata, ConnectError> {
        let shown = format!("the table `{share}.{schema}.{table}`");
        let url = self.url(&["shares", share, "schemas", schema, "tables", table, "metadata"]);
        let body = self
            .client
            .get(self.token()?, &url, self.settings.max_answer_bytes, &shown)?;
        refuse_delta_format(body.capabilities.as_deref(), &shown)?;
        answer::read_answer(&body.bytes, &self.settings.answer)
            .map(|a| a.metadata)
            .map_err(|e| answer_error(e, &shown))
    }

    /// A table's query (`POST …/query`) with `limitHint`.
    fn query(
        &self,
        share: &str,
        schema: &str,
        table: &str,
        limit: u64,
    ) -> Result<answer::Answer, ConnectError> {
        let shown = format!("the table `{share}.{schema}.{table}`");
        let url = self.url(&["shares", share, "schemas", schema, "tables", table, "query"]);
        let body = serde_json::json!({ "limitHint": limit.min(i32::MAX as u64) }).to_string();
        let answer = self.client.post(
            self.token()?,
            &url,
            body.as_bytes(),
            self.settings.max_answer_bytes,
            &shown,
        )?;
        refuse_delta_format(answer.capabilities.as_deref(), &shown)?;
        answer::read_answer(&answer.bytes, &self.settings.answer).map_err(|e| answer_error(e, &shown))
    }

    /// The bytes of a pre-signed file.
    fn file(&self, f: &answer::FileAction, shown: &str) -> Result<Vec<u8>, ConnectError> {
        let max = self.settings.max_file_bytes;
        if f.size.is_some_and(|s| s > max) {
            return Err(client::limit(format!(
                "{PRODUCT}: a file of {shown} is larger than {max} bytes"
            )));
        }
        let lower = f.url.to_ascii_lowercase();
        let https = lower.starts_with("https://");
        if !https && !(lower.starts_with("http://") && !self.settings.encrypt) {
            return Err(client::net(format!(
                "{PRODUCT}: {shown} names a file at `{}`, which is not an HTTPS URL",
                shown_url(&f.url)
            )));
        }
        let what = format!("a file of {shown} (`{}`)", shown_url(&f.url));
        let query = f.url.split_once('?').map(|(_, q)| q.to_string());
        self.client.file(&f.url, max, &what).map_err(|mut e| {
            if let Some(q) = query.as_deref().filter(|q| !q.is_empty()) {
                e.message = e.message.replace(q, "…");
            }
            e
        })
    }
}

/// A server that says it answered in the Delta format: refused.
fn refuse_delta_format(capabilities: Option<&str>, shown: &str) -> Result<(), ConnectError> {
    let delta = capabilities.is_some_and(|c| {
        c.split(';').any(|kv| {
            kv.split_once('=').is_some_and(|(k, v)| {
                k.trim().eq_ignore_ascii_case("responseformat") && v.trim().eq_ignore_ascii_case("delta")
            })
        })
    });
    if delta {
        return Err(unsupported(format!(
            "{PRODUCT}: {shown} is shared in the Delta response format (responseformat=delta: deletion vectors, \
             column mapping), which BIcraft does not read"
        )));
    }
    Ok(())
}

fn entry(name: String, kind: &str, leaf: bool) -> NavEntry {
    NavEntry {
        name,
        kind: kind.to_string(),
        leaf,
        fields: Vec::new(),
    }
}

/// The columns of a table's schema; a type BIcraft does not read refuses the table.
fn columns_of(m: &Metadata, shown: &str) -> Result<Vec<RemoteColumn>, ConnectError> {
    m.fields
        .iter()
        .map(|f| {
            let ty = values::remote_type(&f.ty).map_err(|t| {
                unsupported(format!(
                    "{PRODUCT}: the column `{}` of {shown} has {t}, which BIcraft does not read",
                    f.name.chars().take(80).collect::<String>()
                ))
            })?;
            Ok(RemoteColumn {
                name: f.name.clone(),
                ty,
                comparable: false,
                padded_text: false,
                binary_collation: None,
            })
        })
        .collect()
}

/// One `DeltaSharing.Contents` call: the server's shares, schemas and tables.
pub(crate) struct Navigator {
    store: Arc<Store>,
    row_limit: u64,
    /// The metadata of each table read, by `[share, schema, table]`.
    tables: HashMap<Vec<String>, Metadata>,
    /// What the last table read lacks.
    cut: Option<String>,
}

impl Navigator {
    pub(crate) fn new(store: Store, row_limit: u64) -> Self {
        Self {
            store: Arc::new(store),
            row_limit,
            tables: HashMap::new(),
            cut: None,
        }
    }

    fn table(path: &[String]) -> Result<(&str, &str, &str), ConnectError> {
        match path {
            [share, schema, table] => Ok((share, schema, table)),
            _ => Err(unsupported(format!(
                "{}: a table is a share's schema's table (share, schema, then table)",
                crate::FUNCTION
            ))),
        }
    }

    fn metadata(&mut self, path: &[String]) -> Result<Metadata, ConnectError> {
        if let Some(m) = self.tables.get(path) {
            return Ok(m.clone());
        }
        let (share, schema, table) = Self::table(path)?;
        let m = self.store.metadata(share, schema, table)?;
        self.tables.insert(path.to_vec(), m.clone());
        Ok(m)
    }

    /// The rows of a table: at most `cap` (the row limit, or a smaller row count asked), more
    /// than `max_rows` being an error.
    fn rows(&mut self, path: &[String], cap: u64, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        self.cut = None;
        let (share, schema, table) = Self::table(path)?;
        let shown = format!("the table `{share}.{schema}.{table}`");
        let a = self.store.query(share, schema, table, cap)?;
        let limit = usize::try_from(self.row_limit).unwrap_or(usize::MAX);
        let columns = columns_of(&a.metadata, &shown)?;
        let cap = usize::try_from(cap).unwrap_or(usize::MAX);
        // one row past the evaluator's cap tells it the table is larger
        let want = cap.min(max_rows.saturating_add(1));
        let mut rows: Vec<Vec<RemoteValue>> = Vec::new();
        for f in &a.files {
            if rows.len() >= want {
                break;
            }
            let bytes = self.store.file(f, &shown)?;
            read_file(
                &bytes,
                &a.metadata,
                &columns,
                f,
                want.saturating_sub(rows.len()),
                &mut rows,
                &shown,
            )?;
        }
        if rows.len() > max_rows {
            return Err(client::limit(format!(
                "{PRODUCT}: {shown} has more than {max_rows} rows"
            )));
        }
        // (the server was told the limit, and may have left out the files past it)
        if rows.len() >= limit {
            self.cut = Some(format!(
                "Delta Sharing: the table `{share}.{schema}.{table}` is read up to the call's row limit, {limit} rows, and \
                 may hold more: raise rowLimitHint in the options of {} to have them all",
                crate::FUNCTION
            ));
        }
        Ok(RemoteRows { columns, rows })
    }
}

/// Appends at most `take` rows of one Parquet file to `out`, in the table's column order.
fn read_file(
    bytes: &[u8],
    meta: &Metadata,
    columns: &[RemoteColumn],
    f: &answer::FileAction,
    take: usize,
    out: &mut Vec<Vec<RemoteValue>>,
    shown: &str,
) -> Result<(), ConnectError> {
    let pq_err = |e: bicraft_parquet::Error| match e {
        bicraft_parquet::Error::Limit(m) => client::limit(format!("{PRODUCT}: a file of {shown}: {m}")),
        bicraft_parquet::Error::Unsupported(m) => unsupported(format!("{PRODUCT}: a file of {shown}: {m}")),
        e @ bicraft_parquet::Error::Malformed(_) => {
            source_error(format!("{PRODUCT}: a file of {shown}: {e}"))
        }
    };
    let caps = bicraft_parquet::Caps {
        max_rows: take,
        max_columns: crate::answer::MAX_COLUMNS,
        ..bicraft_parquet::Caps::default()
    };
    let mut reader = bicraft_parquet::Reader::open(bytes, &caps).map_err(pq_err)?;
    let doc = reader.read_rows(Some(take)).map_err(pq_err)?;
    let mut file_columns: Vec<Option<bicraft_parquet::Column>> = doc.columns.into_iter().map(Some).collect();
    let mut by_column: Vec<Vec<RemoteValue>> = Vec::with_capacity(columns.len());
    for (field, col) in meta.fields.iter().zip(columns) {
        let bad_column = |m: String| {
            source_error(format!(
                "{PRODUCT}: the column `{}` of {shown}: {m}",
                field.name.chars().take(80).collect::<String>()
            ))
        };
        if meta.partition_columns.contains(&field.name) {
            let text = f
                .partition_values
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&field.name))
                .and_then(|(_, v)| v.as_deref());
            let v = values::partition(text, &field.ty).map_err(|m| {
                if matches!(field.ty, answer::DeltaType::Binary | answer::DeltaType::Other(_)) {
                    unsupported(format!(
                        "{PRODUCT}: the column `{}` of {shown} is {m}, which BIcraft does not read",
                        field.name.chars().take(80).collect::<String>()
                    ))
                } else {
                    bad_column(m)
                }
            })?;
            by_column.push(vec![v; doc.rows]);
            continue;
        }
        let at = file_columns
            .iter()
            .position(|c| c.as_ref().is_some_and(|c| c.name == field.name))
            .or_else(|| {
                file_columns.iter().position(|c| {
                    c.as_ref()
                        .is_some_and(|c| c.name.eq_ignore_ascii_case(&field.name))
                })
            });
        let Some(c) = at.and_then(|i| file_columns.get_mut(i)).and_then(Option::take) else {
            // a column added to the table after the file was written
            by_column.push(vec![RemoteValue::Null; doc.rows]);
            continue;
        };
        if !values::fits(col.ty, c.ty) {
            return Err(bad_column(format!(
                "a file holds it as {:?}, not as the table's schema types it",
                c.ty
            )));
        }
        let vals = c
            .values
            .into_iter()
            .map(|v| values::cell(v, col.ty))
            .collect::<Result<Vec<_>, _>>()
            .map_err(bad_column)?;
        by_column.push(vals);
    }
    out.try_reserve(doc.rows)
        .map_err(|_| client::limit(format!("{PRODUCT}: cannot hold the rows of {shown}")))?;
    let mut iters: Vec<_> = by_column.into_iter().map(Vec::into_iter).collect();
    for _ in 0..doc.rows {
        out.push(
            iters
                .iter_mut()
                .map(|i| i.next().unwrap_or(RemoteValue::Null))
                .collect(),
        );
    }
    Ok(())
}

impl Source for Navigator {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        Ok(match (path.len(), kind) {
            (0, Some("Share")) => Some(entry(name.to_string(), "Share", false)),
            (1, Some("Schema")) => Some(entry(name.to_string(), "Schema", false)),
            (2, Some("Table")) => Some(entry(name.to_string(), "Table", true)),
            _ => None,
        })
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(match path {
            [] => self
                .store
                .list(&["shares"], "the shares")?
                .into_iter()
                .map(|n| entry(n, "Share", false))
                .collect(),
            [share] => self
                .store
                .list(&["shares", share, "schemas"], &format!("the share `{share}`"))?
                .into_iter()
                .map(|n| entry(n, "Schema", false))
                .collect(),
            [share, schema] => self
                .store
                .list(
                    &["shares", share, "schemas", schema, "tables"],
                    &format!("the schema `{share}.{schema}`"),
                )?
                .into_iter()
                .map(|n| entry(n, "Table", true))
                .collect(),
            _ => {
                return Err(unsupported(format!(
                    "{}: navigation goes three levels deep (share, schema, table)",
                    crate::FUNCTION
                )));
            }
        })
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let m = self.metadata(path)?;
        let (share, schema, table) = Self::table(path)?;
        columns_of(&m, &format!("the table `{share}.{schema}.{table}`"))
    }

    fn cut(&mut self) -> Vec<String> {
        self.cut.iter().cloned().collect()
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if q.group.is_some() || !q.joins.is_empty() || !q.sort.is_empty() {
            return Err(unsupported(format!(
                "{}: bicraft sends no grouping, join or sort to a Delta Sharing server",
                crate::FUNCTION
            )));
        }
        // a row count asked with no filter before it reads only those rows
        let cap = match q.limit {
            Some(l) if q.filter.is_empty() => l.min(self.row_limit),
            _ => self.row_limit,
        };
        let RemoteRows { columns: all, rows } = self.rows(&q.table, cap, max_rows)?;
        let mut rows = rows;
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
                        unsupported(format!("{}: a filter bicraft cannot apply here", crate::FUNCTION))
                    })?;
                }
                if keep {
                    kept.push(r);
                }
            }
            rows = kept;
        }
        if let Some(l) = q.limit {
            if u64::try_from(rows.len()).is_ok_and(|n| n >= l) {
                self.cut = None;
            }
            rows.truncate(usize::try_from(l).unwrap_or(usize::MAX));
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

    #[test]
    fn segments_and_shown_urls() {
        assert_eq!(bicraft_env::encode::url_part("a b/c"), "a%20b%2Fc");
        assert_eq!(
            shown_url("https://b.s3.x/f.parquet?X-Amz-Signature=abc"),
            "https://b.s3.x/f.parquet"
        );
        assert!(
            refuse_delta_format(Some("responseformat=delta;readerfeatures=deletionvectors"), "t").is_err()
        );
        assert!(refuse_delta_format(Some("responseformat=parquet"), "t").is_ok());
    }
}
