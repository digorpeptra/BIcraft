//! The navigation table and tables of `Fhir.Contents(url, searchQuery)` (see the crate's
//! documentation and docs/formats/fhir.md):
//!
//! - the resource types the CapabilityStatement says the server searches (`GET [base]/metadata`),
//!   each a table (`Kind = "Table"`) navigated by `Name`; with a `searchQuery`, its resource type
//!   alone, without reading the CapabilityStatement;
//! - a resource type's rows: the search `GET [base]/<Type>?<parameters>` (`_count` added when the
//!   parameters set none), then each Bundle's `next` link, which must be on the server's base and
//!   never repeat, bounded in pages, bytes and resources; the rows are read once per call and kept.
//!
//! Filters, sorts and aggregates are not sent to the server (query folding into search
//! parameters is not implemented): no column is marked comparable, so the evaluator keeps them,
//! but for null tests, which run here.
//!
//! Role: read table (import-mode)

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, NavEntry, RemoteColumn, RemoteQuery, RemoteRows, RemoteValue, Source,
};

use crate::client::{self, Client, PRODUCT};
use crate::{Credential, CredentialProvider, Search, Server, Settings, bundle};

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message.into())
}

fn source_error(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::DataSource, message.into())
}

/// A malformed answer (a failure of the server) or a bound.
fn answer_error(m: String, shown: &str) -> ConnectError {
    if m.contains("more than") {
        client::limit(format!("{PRODUCT}: {shown}: {m}"))
    } else {
        client::net(format!("{PRODUCT}: {shown}: {m}"))
    }
}

/// A link as errors show it: without its query string.
fn shown_url(url: &str) -> String {
    url.split(['?', '#'])
        .next()
        .unwrap_or("")
        .chars()
        .take(200)
        .collect()
}

/// Whether `url` is on the server's base: the same scheme and authority, a path at or under the
/// base's, and nothing a request must not carry.
pub(crate) fn on_base(server: &Server, url: &str) -> bool {
    let Some((tls, authority, rest)) = crate::split_url(url) else {
        return false;
    };
    let origin = format!(
        "{}://{}",
        if tls { "https" } else { "http" },
        authority.to_ascii_lowercase()
    );
    let path = rest.split(['?', '#']).next().unwrap_or("");
    let under = match path.strip_prefix(server.path.as_str()) {
        Some(after) => after.is_empty() || after.starts_with('/'),
        None => false,
    };
    origin == server.origin && under && !rest.contains('#') && url.len() <= 8192
}

/// What a call reads with: the client, the server and its sign-in.
pub(crate) struct Store {
    client: Client,
    server: Server,
    provider: CredentialProvider,
    credential: OnceLock<Result<Credential, String>>,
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

    /// The server's sign-in, asked once.
    fn credential(&self) -> Result<&Credential, ConnectError> {
        self.credential
            .get_or_init(|| (self.provider)(&self.server.base()))
            .as_ref()
            .map_err(|m| ConnectError::new(ConnectErrorKind::Credentials, m.clone()))
    }

    /// The resource types the server searches.
    fn types(&self) -> Result<Vec<String>, ConnectError> {
        let shown = "the server's CapabilityStatement (/metadata)";
        let url = format!("{}/metadata", self.server.base());
        let body = self
            .client
            .get(self.credential()?, &url, self.settings.max_page_bytes, shown)?;
        bundle::read_types(&body, self.settings.max_resources).map_err(|m| answer_error(m, shown))
    }

    /// Every resource of a search, page by page.
    fn search(&self, search: &Search) -> Result<RemoteRows, ConnectError> {
        let shown = format!("the search of {}", search.resource_type);
        let credential = self.credential()?;
        let mut url = format!("{}/{}", self.server.base(), search.resource_type);
        let mut query = search.parameters.clone();
        let sets_count = query
            .split('&')
            .any(|p| p == "_count" || p.starts_with("_count="));
        if let (Some(n), false) = (self.settings.page_size, sets_count) {
            if !query.is_empty() {
                query.push('&');
            }
            query.push_str(&format!("_count={n}"));
        }
        if !query.is_empty() {
            url.push('?');
            url.push_str(&query);
        }
        let max = self.settings.max_resources;
        let mut resources = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for _ in 0..self.settings.max_pages {
            let body = self
                .client
                .get(credential, &url, self.settings.max_page_bytes, &shown)?;
            let page = bundle::read_bundle(&body, max.saturating_sub(resources.len()))
                .map_err(|m| answer_error(m, &shown))?;
            resources.extend(page.resources);
            seen.insert(url);
            match page.next {
                None => {
                    return bundle::rows(resources).map_err(|m| answer_error(m, &shown));
                }
                Some(next) if !on_base(&self.server, &next) => {
                    return Err(client::net(format!(
                        "{PRODUCT}: {shown} gave a next link to `{}`, which is not on the server's URL `{}`; \
                         bicraft follows links on that URL only",
                        shown_url(&next),
                        self.server.base()
                    )));
                }
                Some(next) if seen.contains(&next) => {
                    return Err(client::net(format!(
                        "{PRODUCT}: {shown} gave the same next link twice"
                    )));
                }
                Some(next) => url = next,
            }
        }
        Err(client::limit(format!(
            "{PRODUCT}: {shown} has more than {} pages",
            self.settings.max_pages
        )))
    }
}

/// One `Fhir.Contents` call: the server's resource types and their searches.
pub(crate) struct Navigator {
    store: Arc<Store>,
    search: Option<Search>,
    /// The rows of each resource type read, by type.
    tables: HashMap<String, RemoteRows>,
}

impl Navigator {
    pub(crate) fn new(store: Store, search: Option<Search>) -> Self {
        Self {
            store: Arc::new(store),
            search,
            tables: HashMap::new(),
        }
    }

    /// The rows of the resource type at `path`, read once.
    fn table(&mut self, path: &[String]) -> Result<&RemoteRows, ConnectError> {
        let [ty] = path else {
            return Err(unsupported(format!(
                "{}: a table is one of the server's resource types",
                crate::FUNCTION
            )));
        };
        if !self.tables.contains_key(ty) {
            let search = match &self.search {
                Some(s) if &s.resource_type == ty => s.clone(),
                Some(s) => {
                    return Err(source_error(format!(
                        "{PRODUCT}: the search query searches {}, not {ty}",
                        s.resource_type
                    )));
                }
                None if crate::is_type_name(ty) => Search {
                    resource_type: ty.clone(),
                    parameters: String::new(),
                },
                None => return Err(source_error(format!("{PRODUCT}: `{ty}` is not a resource type"))),
            };
            let rows = self.store.search(&search)?;
            self.tables.insert(ty.clone(), rows);
        }
        self.tables
            .get(ty)
            .ok_or_else(|| source_error(format!("{PRODUCT}: no rows for {ty}")))
    }
}

impl Source for Navigator {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if !path.is_empty() {
            return Err(unsupported(format!(
                "{}: navigation goes one level deep (the resource types)",
                crate::FUNCTION
            )));
        }
        let types = match &self.search {
            Some(s) => vec![s.resource_type.clone()],
            None => self.store.types()?,
        };
        Ok(types
            .into_iter()
            .map(|name| NavEntry {
                name,
                kind: "Table".into(),
                leaf: true,
                fields: Vec::new(),
            })
            .collect())
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(self.table(path)?.columns.clone())
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if q.group.is_some() || !q.joins.is_empty() || !q.sort.is_empty() {
            return Err(unsupported(format!(
                "{}: bicraft sends no grouping, join or sort to a FHIR server",
                crate::FUNCTION
            )));
        }
        let table = self.table(&q.table)?;
        let all = &table.columns;
        let mut rows: Vec<&Vec<RemoteValue>> = Vec::new();
        for r in &table.rows {
            if q.limit
                .is_some_and(|l| u64::try_from(rows.len()).unwrap_or(u64::MAX) >= l)
            {
                break;
            }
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
                rows.push(r);
            }
        }
        if rows.len() > max_rows {
            return Err(client::limit(format!(
                "{PRODUCT}: the table has more than {max_rows} rows"
            )));
        }
        let at: Vec<usize> = match &q.columns {
            None => (0..all.len()).collect(),
            Some(names) => names
                .iter()
                .map(|n| {
                    all.iter()
                        .position(|c| &c.name == n)
                        .ok_or_else(|| source_error(format!("{PRODUCT}: no column `{n}`")))
                })
                .collect::<Result<_, _>>()?,
        };
        Ok(RemoteRows {
            columns: at.iter().filter_map(|&i| all.get(i).cloned()).collect(),
            rows: rows
                .into_iter()
                .map(|r| {
                    at.iter()
                        .map(|&i| r.get(i).cloned().unwrap_or(RemoteValue::Null))
                        .collect()
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_stay_on_the_base() {
        let s = crate::server("https://fhir.example.com/r4").unwrap();
        for ok in [
            "https://fhir.example.com/r4/Patient?_page=2",
            "https://FHIR.example.com/r4?_getpages=abc&_getpagesoffset=20",
            "HTTPS://fhir.example.com/r4/",
        ] {
            assert!(on_base(&s, ok), "{ok}");
        }
        for bad in [
            "https://evil.example.com/r4/Patient",
            "http://fhir.example.com/r4/Patient",
            "https://fhir.example.com:8443/r4/Patient",
            "https://fhir.example.com/r4x/Patient",
            "https://fhir.example.com/other",
            "https://user@fhir.example.com/r4/Patient",
            "https://fhir.example.com/r4/Patient#x",
            "/r4/Patient?_page=2",
            "Patient?_page=2",
        ] {
            assert!(!on_base(&s, bad), "{bad}");
        }
        let root = crate::server("https://h").unwrap();
        assert!(on_base(&root, "https://h/Patient?p=2"));
    }
}
