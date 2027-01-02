//! The navigation table and tables of `Fhir.Contents(url, searchQuery)` (see the crate's
//! documentation and docs/formats/fhir.md):
//!
//! - the resource types the CapabilityStatement says the server searches (`GET [base]/metadata`),
//!   each a table (`Kind = "Table"`) navigated by `Name`; with a `searchQuery`, its resource type
//!   alone, without reading the CapabilityStatement;
//! - a resource type's rows: the search `GET [base]/<Type>?<parameters>` (`_count` added when the
//!   parameters set none), then each Bundle's `next` link, which must be on the server's base and
//!   never repeat, bounded in pages, bytes and resources. Its columns are those of the type's
//!   StructureDefinition when the server serves it (`GET [base]/StructureDefinition/<Type>`,
//!   [`crate::schema`], typed), else the elements of the resources read ([`bundle::rows`],
//!   untyped).
//!
//! A table read whole is read once per call and kept. A query with a row limit (a preview's
//! `Table.FirstN`) reads pages only until it has its rows, asking pages of that size when it
//! filters nothing; a limit of 0 reads nothing when the columns are known. A filter on a typed
//! column folds into the search parameters the server declares ([`crate::fold`]); every filter
//! is applied again to the rows read, so folding never changes the rows. Sorts, groups and joins
//! are not sent to the server: the evaluator runs them.
//!
//! Role: read table (import-mode)

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, NavEntry, Pred, RemoteColumn, RemoteQuery, RemoteRows, RemoteValue,
    Source,
};
use serde_json::{Map, Value};

use crate::client::{self, Client, PRODUCT};
use crate::schema::{self, Element};
use crate::{Credential, CredentialProvider, Search, Server, Settings, bundle, fold};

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

    /// The CapabilityStatement (`GET [base]/metadata`), as the server answered it.
    fn metadata(&self) -> Result<Vec<u8>, ConnectError> {
        let url = format!("{}/metadata", self.server.base());
        self.client
            .get(self.credential()?, &url, self.settings.max_page_bytes, METADATA)
    }

    /// The top-level elements of `ty` from the server's StructureDefinition of it; `None` when
    /// the server does not serve one bicraft reads (any failure: the table is then untyped).
    fn definition(&self, ty: &str) -> Option<Vec<Element>> {
        let shown = format!("the StructureDefinition of {ty}");
        let url = format!("{}/StructureDefinition/{ty}", self.server.base());
        let body = self
            .client
            .get(
                self.credential().ok()?,
                &url,
                self.settings.max_page_bytes,
                &shown,
            )
            .ok()?;
        schema::read_definition(&body, ty).ok()
    }

    /// The pages of a search, its parameters then `extra` (folded filters, already encoded) and
    /// `_count` (`count`, or the connector's page size, unless the search sets one), each page's
    /// resources handed to `page` until it says to stop (true) or there is no `next` link. Gives what the server warns
    /// of about the search.
    fn pages(
        &self,
        search: &Search,
        extra: &[(String, String)],
        count: Option<u64>,
        page: &mut dyn FnMut(Vec<Map<String, Value>>) -> Result<bool, ConnectError>,
    ) -> Result<Vec<String>, ConnectError> {
        let shown = format!("the search of {}", search.resource_type);
        let credential = self.credential()?;
        let mut url = format!("{}/{}", self.server.base(), search.resource_type);
        let mut parts: Vec<String> = Vec::new();
        if !search.parameters.is_empty() {
            parts.push(search.parameters.clone());
        }
        parts.extend(extra.iter().map(|(k, v)| format!("{k}={v}")));
        let sets_count = search
            .parameters
            .split('&')
            .any(|p| p == "_count" || p.starts_with("_count="));
        let count = count.or(self.settings.page_size.map(u64::from));
        if let (Some(n), false) = (count, sets_count) {
            parts.push(format!("_count={n}"));
        }
        if !parts.is_empty() {
            url.push('?');
            url.push_str(&parts.join("&"));
        }
        let max = self.settings.max_resources;
        let mut read = 0usize;
        let mut seen: HashSet<String> = HashSet::new();
        let mut warned: Vec<String> = Vec::new();
        for _ in 0..self.settings.max_pages {
            let body = self
                .client
                .get(credential, &url, self.settings.max_page_bytes, &shown)?;
            let got =
                bundle::read_bundle(&body, max.saturating_sub(read)).map_err(|m| answer_error(m, &shown))?;
            read = read.saturating_add(got.resources.len());
            seen.insert(url);
            for w in got.warned {
                let w = match credential {
                    Credential::Bearer(t) => t.scrub(&w),
                    Credential::Anonymous => w,
                };
                let of = &search.resource_type;
                let w = format!("{PRODUCT}: the server warns about the search of {of}: {w}");
                if warned.len() < bundle::MAX_WARNED && !warned.contains(&w) {
                    warned.push(w);
                }
            }
            if page(got.resources)? {
                return Ok(warned);
            }
            match got.next {
                None => return Ok(warned),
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

/// How the CapabilityStatement is named in errors.
const METADATA: &str = "the server's CapabilityStatement (/metadata)";

/// Whether every filter of `filter` keeps the row `row` of `columns`.
fn keeps(columns: &[RemoteColumn], row: &[RemoteValue], filter: &[Pred]) -> Result<bool, ConnectError> {
    let at = |name: &str| {
        columns
            .iter()
            .position(|c| c.name == name)
            .and_then(|i| row.get(i))
            .cloned()
    };
    let mut keep = true;
    for p in filter {
        keep &= p
            .holds(&at)
            .ok_or_else(|| unsupported(format!("{}: a filter bicraft cannot apply here", crate::FUNCTION)))?;
    }
    Ok(keep)
}

/// The rows of `table` a query keeps: those every filter keeps, at most its limit, its columns.
fn select(table: &RemoteRows, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let all = &table.columns;
    let mut rows: Vec<&Vec<RemoteValue>> = Vec::new();
    for r in &table.rows {
        if q.limit
            .is_some_and(|l| u64::try_from(rows.len()).unwrap_or(u64::MAX) >= l)
        {
            break;
        }
        if keeps(all, r, &q.filter)? {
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

/// Rows of `filter` kept in `table`, counted up to `want`.
fn kept(table: &RemoteRows, filter: &[Pred], want: u64) -> Result<u64, ConnectError> {
    let mut n = 0u64;
    for r in &table.rows {
        if n >= want {
            break;
        }
        if keeps(&table.columns, r, filter)? {
            n = n.saturating_add(1);
        }
    }
    Ok(n)
}

/// One `Fhir.Contents` call: the server's resource types and their searches.
pub(crate) struct Navigator {
    store: Arc<Store>,
    search: Option<Search>,
    /// The rows of each resource type read whole, and what the server warned of, by type.
    tables: HashMap<String, (RemoteRows, Vec<String>)>,
    /// What the server warned of about the last rows given ([`Source::cut`]).
    cut: Vec<String>,
    /// Each resource type's elements from its StructureDefinition (`None`: not served), by type.
    schemas: HashMap<String, Option<Arc<Vec<Element>>>>,
    /// The CapabilityStatement, once read (`None` inside: it could not be read).
    capability: Option<Option<Value>>,
}

impl Navigator {
    pub(crate) fn new(store: Store, search: Option<Search>) -> Self {
        Self {
            store: Arc::new(store),
            search,
            tables: HashMap::new(),
            cut: Vec::new(),
            schemas: HashMap::new(),
            capability: None,
        }
    }

    /// The search of the resource type at `path`: the search query's, or every resource of it.
    fn search_of(&self, path: &[String]) -> Result<Search, ConnectError> {
        let [ty] = path else {
            return Err(unsupported(format!(
                "{}: a table is one of the server's resource types",
                crate::FUNCTION
            )));
        };
        match &self.search {
            Some(s) if &s.resource_type == ty => Ok(s.clone()),
            Some(s) => Err(source_error(format!(
                "{PRODUCT}: the search query searches {}, not {ty}",
                s.resource_type
            ))),
            None if crate::is_type_name(ty) => Ok(Search {
                resource_type: ty.clone(),
                parameters: String::new(),
            }),
            None => Err(source_error(format!("{PRODUCT}: `{ty}` is not a resource type"))),
        }
    }

    /// The elements of `ty`, its StructureDefinition read once.
    fn schema(&mut self, ty: &str) -> Option<Arc<Vec<Element>>> {
        if !self.schemas.contains_key(ty) {
            let s = self.store.definition(ty).map(Arc::new);
            self.schemas.insert(ty.to_string(), s);
        }
        self.schemas.get(ty).cloned().flatten()
    }

    /// The search parameters the server declares for `ty` (none when its CapabilityStatement
    /// cannot be read: nothing folds).
    fn params(&mut self, ty: &str) -> Vec<fold::Param> {
        if self.capability.is_none() {
            let cs = self
                .store
                .metadata()
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
            self.capability = Some(cs);
        }
        match &self.capability {
            Some(Some(cs)) => fold::read_params(cs, ty),
            _ => Vec::new(),
        }
    }

    /// Reads `search`: its parameters then `extra`, `_count` `count`, the pages until `enough`
    /// says the rows read so far are enough (never, for a whole read); with what the server warns of.
    fn read(
        &self,
        search: &Search,
        schema: Option<&[Element]>,
        extra: &[(String, String)],
        count: Option<u64>,
        enough: &dyn Fn(&RemoteRows) -> Result<bool, ConnectError>,
    ) -> Result<(RemoteRows, Vec<String>), ConnectError> {
        let shown = format!("the search of {}", search.resource_type);
        match schema {
            Some(elements) => {
                let mut table = RemoteRows {
                    columns: schema::columns(elements),
                    rows: Vec::new(),
                };
                let warned = self.store.pages(search, extra, count, &mut |resources| {
                    for r in resources {
                        table
                            .rows
                            .push(schema::row(elements, r).map_err(|m| answer_error(m, &shown))?);
                    }
                    enough(&table)
                })?;
                Ok((table, warned))
            }
            None => {
                let mut resources = Vec::new();
                let warned = self.store.pages(search, extra, count, &mut |page| {
                    resources.extend(page);
                    enough(&bundle::rows(resources.clone()).map_err(|m| answer_error(m, &shown))?)
                })?;
                let table = bundle::rows(resources).map_err(|m| answer_error(m, &shown))?;
                Ok((table, warned))
            }
        }
    }

    /// The rows of the resource type at `path`, read whole once.
    fn table(&mut self, path: &[String]) -> Result<&(RemoteRows, Vec<String>), ConnectError> {
        let search = self.search_of(path)?;
        let ty = search.resource_type.clone();
        if !self.tables.contains_key(&ty) {
            let schema = self.schema(&ty);
            let rows = self.read(&search, schema.as_deref().map(Vec::as_slice), &[], None, &|_| {
                Ok(false)
            })?;
            self.tables.insert(ty.clone(), rows);
        }
        self.tables
            .get(&ty)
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
            None => {
                let body = self.store.metadata()?;
                let types = bundle::read_types(&body, self.store.settings.max_resources)
                    .map_err(|m| answer_error(m, METADATA))?;
                self.capability = Some(serde_json::from_slice::<Value>(&body).ok());
                types
            }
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

    /// With the type's StructureDefinition, its columns without reading a row; else those of
    /// every resource of the search.
    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let search = self.search_of(path)?;
        if let Some((t, _)) = self.tables.get(&search.resource_type) {
            return Ok(t.columns.clone());
        }
        if let Some(s) = self.schema(&search.resource_type) {
            return Ok(schema::columns(&s));
        }
        Ok(self.table(path)?.0.columns.clone())
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if q.group.is_some() || !q.joins.is_empty() || !q.sort.is_empty() {
            return Err(unsupported(format!(
                "{}: bicraft sends no grouping, join or sort to a FHIR server",
                crate::FUNCTION
            )));
        }
        self.cut.clear();
        let search = self.search_of(&q.table)?;
        let ty = search.resource_type.clone();
        if !self.tables.contains_key(&ty) {
            let schema = self.schema(&ty);
            let elements = schema.as_deref().map(Vec::as_slice);
            let extra = match elements {
                Some(e) if !q.filter.is_empty() => {
                    let params = self.params(&ty);
                    fold::parameters(&q.filter, e, &params)
                }
                _ => Vec::new(),
            };
            // a limit stops the paging once its rows are read (a limit of 0 too, when the
            // columns are known without reading)
            let limit = q.limit.filter(|&l| l > 0 || elements.is_some());
            if limit.is_some() || !extra.is_empty() {
                let (rows, warned) = match limit {
                    Some(0) => (
                        RemoteRows {
                            columns: elements.map(schema::columns).unwrap_or_default(),
                            rows: Vec::new(),
                        },
                        Vec::new(),
                    ),
                    _ => {
                        // the page size the limit asks for, when nothing is filtered here
                        let count = limit.filter(|_| q.filter.is_empty()).map(|l| {
                            match self.store.settings.page_size {
                                Some(p) => l.min(u64::from(p)),
                                None => l,
                            }
                        });
                        let enough = |t: &RemoteRows| match limit {
                            Some(l) => Ok(kept(t, &q.filter, l)? >= l),
                            None => Ok(false),
                        };
                        self.read(&search, elements, &extra, count, &enough)?
                    }
                };
                self.cut = warned;
                return select(&rows, q, max_rows);
            }
        }
        let (table, warned) = self.table(&q.table)?;
        let warned = warned.clone();
        let rows = select(table, q, max_rows)?;
        self.cut = warned;
        Ok(rows)
    }

    fn cut(&mut self) -> Vec<String> {
        self.cut.clone()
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
