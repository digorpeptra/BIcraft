//! `OData.Feed(serviceUri, headers, options)`: an OData service (JSON format, OData v4; the v3
//! JSON light names are read too, and v2/v3 Atom XML and verbose JSON through
//! [`crate::legacy`]), with the credential stored for its URL.
//!
//! - The service document lists the entity sets: the navigation table (`Name`, `Data`,
//!   `Signature` `"table"`, `Kind` `"Table"`), then its singletons (`Data` the entity, a record
//!   read when used; `Signature` `"record"`, `Kind` `"Record"`) and the function imports of
//!   `$metadata` (`Data` an M function, [`crate::odata_nav::Function`]; `Kind` `"Function"`).
//!   A feed URL that is an entity set (its `@odata.context` has a `#` fragment) is that table
//!   itself, and nothing folds into it.
//! - `$metadata` (CSDL, [`crate::csdl`]) gives the columns and their M types.
//! - The folded query of a table ([`RemoteQuery`]) becomes the system query options `$select`,
//!   `$filter` (comparisons with `eq ne lt le gt ge`, `null` tests, `and`; dates and
//!   `dateTimeOffset` values among the literals), `$orderby` and `$top`;
//!   server-driven paging (`@odata.nextLink`) is followed on the feed's own origin.
//!
//! See docs/formats/odata.md.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{
    Arg, CmpOp, ConnectError, ConnectErrorKind, Lazy, Literal, NavData, NavEntry, Pred, RemoteColumn,
    RemoteQuery, RemoteRows, RemoteType, RemoteValue, SortKey, Source, ticks_below,
};
use serde_json::Value;

use crate::csdl::{self, Metadata, Property};
use crate::http::{self, Client, Handling, Request, net, source, unsupported};
use crate::odata_nav::{self, Service};

/// JSON light first; a v2 or v3 service without it answers in verbose JSON or Atom XML
/// ([`crate::legacy`]).
const ACCEPT_JSON: &str = "application/json;odata.metadata=minimal;IEEE754Compatible=true, \
application/json;q=0.9, application/atom+xml;q=0.8, application/atomsvc+xml;q=0.8, application/xml;q=0.7";

/// The system query option that reads navigation properties inline, the only one `Query` takes.
const EXPAND: &str = "$expand";

/// The checked arguments of an `OData.Feed` call.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// Custom query options (`Query = [...]`), sent with every request.
    pub query: Vec<(String, String)>,
    pub timeout: Option<Duration>,
    /// `MoreColumns = true`: the [`MORE`] column of the entity sets of open types.
    pub more_columns: bool,
    /// `FunctionOverloads`: whether each overload of a function import is an entry of its own, or all of
    /// them one; `None`: the first for v4, the second for v3 (Learn).
    pub function_overloads: Option<bool>,
    /// `OmitValues = ODataOmitValues.Nulls`: the service may leave the nulls out of its answers.
    pub omit_nulls: bool,
}

/// The column of the fields an entity set's type does not declare (Learn, *OData.Feed*,
/// `MoreColumns`).
pub const MORE: &str = "More Columns";

fn texts(a: &Arg, what: &str) -> Result<Vec<(String, String)>, ConnectError> {
    let Arg::Record(fields) = a else {
        return Err(unsupported(format!("OData.Feed: `{what}` must be a record")));
    };
    fields
        .iter()
        .map(|(n, v)| match v {
            Arg::Text(t) => Ok((n.clone(), t.clone())),
            _ => Err(unsupported(format!(
                "OData.Feed: the value of `{what}[{n}]` must be text"
            ))),
        })
        .collect()
}

/// Checks a call's arguments.
pub fn options(args: &[Arg]) -> Result<Options, ConnectError> {
    let url = match args.first() {
        Some(Arg::Text(u)) => http::escape(u),
        _ => return Err(unsupported("OData.Feed: the service URL must be text")),
    };
    if args.len() > 3 {
        return Err(unsupported(
            "OData.Feed takes a URL, a headers record and an options record",
        ));
    }
    http::check_url(&url)?;
    let mut out = Options {
        url,
        headers: Vec::new(),
        query: Vec::new(),
        timeout: None,
        more_columns: false,
        function_overloads: None,
        omit_nulls: false,
    };
    match args.get(1) {
        None | Some(Arg::Null) => {}
        Some(h) => out.headers = texts(h, "headers")?,
    }
    match args.get(2) {
        None | Some(Arg::Null) => {}
        Some(Arg::Record(fields)) => {
            for (name, v) in fields {
                if matches!(v, Arg::Null) {
                    continue;
                }
                match name.as_str() {
                    // both implementations read the same service the same way here
                    "Implementation" | "ODataVersion" | "EnableBatch" | "Concurrent" => {}
                    "FunctionOverloads" => match v {
                        Arg::Logical(b) => out.function_overloads = Some(*b),
                        _ => {
                            return Err(unsupported(
                                "OData.Feed: `FunctionOverloads` must be true or false",
                            ));
                        }
                    },
                    "OmitValues" => match v {
                        Arg::Text(t) if t == "nulls" => out.omit_nulls = true,
                        _ => {
                            return Err(unsupported(
                                "OData.Feed: `OmitValues` must be ODataOmitValues.Nulls",
                            ));
                        }
                    },
                    "Headers" => out.headers.extend(texts(v, "Headers")?),
                    "Query" => out.query = texts(v, "Query")?,
                    "Timeout" => match v {
                        Arg::Duration(ms) if *ms > 0 => {
                            out.timeout = Some(Duration::from_millis(ms.unsigned_abs()))
                        }
                        _ => return Err(unsupported("OData.Feed: `Timeout` must be a positive duration")),
                    },
                    "MoreColumns" => match v {
                        Arg::Logical(b) => out.more_columns = *b,
                        _ => return Err(unsupported("OData.Feed: `MoreColumns` must be true or false")),
                    },
                    // the cache is an evaluation's, and nothing is sent that long
                    "ExcludedFromCacheKey" | "MaxUriLength" => {}
                    other => {
                        return Err(unsupported(format!(
                            "OData.Feed: the option `{other}` is not supported by bicraft"
                        )));
                    }
                }
            }
        }
        Some(_) => return Err(unsupported("OData.Feed: the options must be a record")),
    }
    http::check_headers(&out.headers)?;
    // `$expand` reads navigation properties inline (sent with the entity sets' requests only)
    if out.query.iter().any(|(k, _)| k.starts_with('$') && k != EXPAND) {
        return Err(unsupported(
            "OData.Feed: system query options ($select, $filter, …) are not custom query options",
        ));
    }
    Ok(out)
}

/// An entity set or a singleton of the service document.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    name: String,
    url: String,
    singleton: bool,
}

/// The `Kind` of a singleton's and of a function import's navigation entries.
const RECORD: &str = "Record";
const FUNCTION: &str = "Function";

/// The value at a feed's URL that is no list of entities.
enum Single {
    /// An entity of the entity set.
    Entity { set: String, entity: Value },
    /// A raw value (`…/$count`, `…/Name/$value`).
    Plain(RemoteValue),
    /// A value of the type or the property that the context's fragment names.
    Property { fragment: String, doc: Value },
}

enum Root {
    Service(Vec<Entry>),
    /// The feed is one value (an entity, a property's value, a `$count`), read at [`Feed::open`].
    Value(Single),
    /// The feed is an entity set: its name in `$metadata` and its first page.
    Table {
        set: String,
        first: Value,
    },
}

/// A text column read from an instance annotation of another property: Dataverse's
/// `<field>_display` columns, the `OData.Community.Display.V1.FormattedValue` of `<field>`
/// ([`crate::dynamics`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotated {
    pub column: String,
    pub property: String,
    pub annotation: String,
}

/// One `OData.Feed` call.
pub struct Feed {
    client: Arc<Client>,
    opts: Options,
    root: Root,
    /// A v2 or v3 service (no `@odata.context`): dates fold as `datetime'…'` literals.
    legacy: bool,
    metadata_url: String,
    metadata: Option<Arc<Metadata>>,
    /// What the values of the feed's rows share ([`Feed::service`]).
    service: Option<Arc<Service>>,
    /// Columns in name order instead of `$metadata` order.
    sorted: bool,
    /// Annotation columns by entity set ([`Feed::annotate`]).
    annotated: HashMap<String, Vec<Annotated>>,
    /// Whether `$metadata` is read with the custom query options too ([`Feed::query_on_metadata`]).
    metadata_query: bool,
    /// The only properties a `$filter` may compare, with `lt le eq ge gt` joined by `and`, and no
    /// `$orderby` ([`Feed::filter_only`]); `None`: the OData connector's whole folding.
    filter_only: Option<&'static [&'static str]>,
}

/// The feed URL as a base for relative URLs: without query, ending with `/`.
fn base(url: &str) -> String {
    let mut b = url.split(['?', '#']).next().unwrap_or(url).to_string();
    if !b.ends_with('/') {
        b.push('/');
    }
    b
}

fn context(v: &Value) -> Option<&str> {
    v.get("@odata.context")
        .or_else(|| v.get("odata.metadata"))
        // OData 4.01 lets a service leave `odata.` out of its annotations' names
        .or_else(|| v.get("@context"))
        .and_then(Value::as_str)
}

pub(crate) fn next_link(v: &Value) -> Option<&str> {
    v.get("@odata.nextLink")
        .or_else(|| v.get("odata.nextLink"))
        .or_else(|| v.get("@nextLink"))
        .and_then(Value::as_str)
}

/// The message of an OData error body (v4 `error.message`, v3 `odata.error.message.value`,
/// verbose `error.message.value`, the `message` element of an XML error).
fn error_message(body: &[u8]) -> Option<String> {
    if crate::legacy::is_xml(body) {
        let text = std::str::from_utf8(body).ok()?;
        if !crate::csdl::shallow(text) {
            return None;
        }
        let opts = roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 100_000,
            ..roxmltree::ParsingOptions::default()
        };
        let doc = roxmltree::Document::parse_with_options(text.trim_start_matches('\u{feff}'), opts).ok()?;
        let m = doc
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "message")?;
        return m.text().map(http::clip);
    }
    error_text(&serde_json::from_slice(body).ok()?)
}

/// The message of a JSON error object ([`error_message`]).
fn error_text(v: &Value) -> Option<String> {
    let m = v
        .pointer("/error/message")
        .or_else(|| v.pointer("/odata.error/message/value"))?;
    match m {
        Value::String(s) => Some(http::clip(s)),
        Value::Object(_) => m.get("value").and_then(Value::as_str).map(http::clip),
        _ => None,
    }
}

/// An error the service wrote into an answer it had begun with a success status (OData v4
/// *Part 1: Protocol*, 9.4, in-stream errors): beside the entities, or in place of one.
pub(crate) fn stopped(page: &Value, url: &str) -> Result<(), ConnectError> {
    // a property may have that name: the service's error stands alone, or beside the entities
    let alone = |v: &&Value| {
        let annotation = |k: &String| k.contains('@') || k.starts_with("odata.");
        v.as_object()
            .is_some_and(|o| o.keys().all(|k| k == "error" || annotation(k)))
    };
    let rows = page.get("value").and_then(Value::as_array);
    let whole = Some(page).filter(|p| rows.is_some() || alone(p));
    let last = rows.and_then(|l| l.last()).filter(alone);
    match whole.and_then(error_text).or_else(|| last.and_then(error_text)) {
        Some(m) => Err(interrupted(url, &m)),
        None => Ok(()),
    }
}

fn interrupted(url: &str, message: &str) -> ConnectError {
    source(format!(
        "OData.Feed: {} stopped with an error: {message}",
        http::clip(url)
    ))
}

/// The message of the error object that ends a body cut short by it (not JSON as a whole).
fn error_at_end(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    let at = ["{\"error\"", "{\"odata.error\""]
        .iter()
        .filter_map(|e| text.rfind(e))
        .max()?;
    let v = serde_json::Deserializer::from_str(text.get(at..)?)
        .into_iter::<Value>()
        .next()?
        .ok()?;
    error_text(&v)
}

impl Feed {
    /// Opens a feed: reads the document at its URL to tell a service from an entity set.
    pub fn open(client: Arc<Client>, mut opts: Options) -> Result<Self, ConnectError> {
        opts.timeout.get_or_insert(client.settings().odata_timeout);
        let url = http::with_query(&opts.url, &custom(&opts.query));
        let resp = client.send_with(&json_request(&opts, &url), usize::MAX, Handling::default())?;
        check_status(&resp, &url)?;
        if resp.url != url {
            // the service lives where it redirects to: its links are there
            let own = opts.url.split_once('?').map(|(_, q)| q);
            let path = resp.url.split(['?', '#']).next().unwrap_or(&resp.url);
            opts.url = own.map_or_else(|| path.to_string(), |q| format!("{path}?{q}"));
            if http::origin(&resp.url) != http::origin(&url) {
                http::leave_credentials(&mut opts.headers);
            }
        }
        let media = resp.content_type.split(';').next().unwrap_or("").trim();
        let root = |root| (root, false, None);
        // a raw value (`…/$count`, `…/Name/$value`) is plain text
        let (root, legacy, ctx) = if media.eq_ignore_ascii_case("text/plain") {
            root(Root::Value(Single::Plain(plain(&resp.body)?)))
        } else {
            let doc = parse_payload(&resp.body, &opts.url)?;
            stopped(&doc, &opts.url)?;
            let ctx = context(&doc).map(str::to_string);
            let legacy = doc
                .get("@odata.context")
                .or_else(|| doc.get("@context"))
                .is_none();
            (document(doc, ctx.as_deref(), &opts.url)?, legacy, ctx)
        };
        let metadata_url = match ctx.as_deref().map(|c| c.split('#').next().unwrap_or(c)) {
            Some(c) if !c.is_empty() => http::resolve(&opts.url, &http::escape(c)),
            _ => http::join_path(&base(&opts.url), "$metadata"),
        };
        let metadata_url = http::on_origin(&metadata_url, &opts.url).ok_or_else(|| {
            net(format!(
                "OData.Feed: the metadata of {} is on another host",
                http::clip(&opts.url)
            ))
        })?;
        http::check_url(&metadata_url)?;
        Ok(Self {
            client,
            opts,
            root,
            legacy,
            metadata_url,
            metadata: None,
            service: None,
            sorted: false,
            annotated: HashMap::new(),
            metadata_query: false,
            filter_only: None,
        })
    }

    /// Gives the columns in name order (ordinal), annotation columns included.
    pub fn sort_columns(&mut self) {
        self.sorted = true;
    }

    /// Adds `columns` to the entity set `set`: each a text column read from an instance
    /// annotation of a property the set has (one whose property it lacks is left out). The
    /// requests then select the property for it.
    pub fn annotate(&mut self, set: &str, columns: Vec<Annotated>) {
        self.annotated.insert(set.to_string(), columns);
    }

    /// Sends the custom query options (`Query`) with the `$metadata` request too, as with every
    /// other request of the feed (the Intune Data Warehouse's `api-version`, [`crate::intune`]).
    pub fn query_on_metadata(&mut self) {
        self.metadata_query = true;
    }

    /// Folds only the row filters a service that filters on `properties` alone accepts (each
    /// condition `lt`, `le`, `eq`, `ge` or `gt` on one of them, named in any case, joined by
    /// `and`) and no sort: the Intune Data Warehouse ([`crate::intune`]). The evaluator filters
    /// and sorts the rest once the rows are read.
    pub fn filter_only(&mut self, properties: &'static [&'static str]) {
        self.filter_only = Some(properties);
    }

    /// Whether [`Feed::annotate`] was called for `set`.
    pub fn is_annotated(&self, set: &str) -> bool {
        self.annotated.contains_key(set)
    }

    /// The entity sets of the service document, by name (none for a feed that is one).
    pub fn set_names(&self) -> Vec<String> {
        match &self.root {
            Root::Service(list) => list
                .iter()
                .filter(|e| !e.singleton)
                .map(|e| e.name.clone())
                .collect(),
            Root::Table { .. } | Root::Value(_) => Vec::new(),
        }
    }

    /// Reads every entity set at `<under>/<name>` below the service root instead of the URL the
    /// service document gives (Business Central's `companies(<id>)/<set>`).
    pub fn rebase_sets(&mut self, under: &str) {
        if let Root::Service(list) = &mut self.root {
            let root = base(&self.opts.url);
            for e in list.iter_mut().filter(|e| !e.singleton) {
                e.url = format!("{}{}/{}", root, under.trim_matches('/'), e.name);
            }
        }
    }

    /// The service root's URL, as given.
    pub fn url(&self) -> &str {
        &self.opts.url
    }

    fn metadata(&mut self) -> Result<&Metadata, ConnectError> {
        if self.metadata.is_none() {
            let url = if self.metadata_query {
                http::with_query(&self.metadata_url, &custom(&self.opts.query))
            } else {
                self.metadata_url.clone()
            };
            let r = Request {
                url,
                headers: with_header(&self.opts.headers, "Accept", "application/xml"),
                body: None,
                timeout: self.opts.timeout,
                api_key_name: None,
            };
            let resp = self.client.send_with(&r, usize::MAX, Handling::default())?;
            check_status(&resp, &r.url)?;
            let text = std::str::from_utf8(&resp.body)
                .map_err(|_| net("OData.Feed: the metadata is not UTF-8 text"))?;
            let m = csdl::parse(text.trim_start_matches('\u{feff}')).map_err(net)?;
            self.metadata = Some(Arc::new(m));
        }
        self.metadata
            .as_deref()
            .ok_or_else(|| net("OData.Feed: the metadata could not be read"))
    }

    /// What the values of the feed's rows share: the client, the metadata and the request
    /// options without `$expand`.
    fn service(&mut self) -> Result<Arc<Service>, ConnectError> {
        if let Some(s) = &self.service {
            return Ok(Arc::clone(s));
        }
        self.metadata()?;
        let metadata = self
            .metadata
            .clone()
            .ok_or_else(|| net("OData.Feed: the metadata could not be read"))?;
        let mut opts = self.opts.clone();
        opts.query = custom(&opts.query);
        if matches!(self.root, Root::Service(_)) {
            // relative links are under the service's root
            opts.url = base(&opts.url);
        }
        let s = Arc::new(Service {
            client: Arc::clone(&self.client),
            opts,
            metadata,
            legacy: self.legacy,
            offline: false,
            calls: std::sync::atomic::AtomicUsize::new(0),
        });
        self.service = Some(Arc::clone(&s));
        Ok(s)
    }

    /// The custom query options and the system query options of `q` for the entity set `set`
    /// (`$expand` from `Query` after them).
    fn pairs(&mut self, set: &str, q: &RemoteQuery) -> Result<Vec<(String, String)>, ConnectError> {
        let m = self.metadata()?;
        let keys = m
            .set(set)
            .and_then(|s| m.entities.get(&s.entity_type))
            .map(|t| t.key.clone())
            .unwrap_or_default();
        let navigation: Vec<String> = self
            .properties(set)?
            .into_iter()
            .filter(Property::is_navigation)
            .map(|p| p.name)
            .collect();
        let mut sent = selected(&self.sent(set, q), &navigation, &keys);
        // the undeclared fields have no names to select
        let more = |c: &String| self.opts.more_columns && c == MORE;
        if q.columns.as_ref().is_some_and(|l| l.iter().any(more)) {
            sent.columns = None;
        }
        let mut pairs = custom(&self.opts.query);
        pairs.extend(system_options_for(&sent, self.legacy));
        pairs.extend(self.opts.query.iter().filter(|(k, _)| k == EXPAND).cloned());
        Ok(pairs)
    }

    /// The entity set at `path` (`[]` for a feed that is one) and its URL.
    fn set_at(&self, path: &[String]) -> Result<(String, Option<String>), ConnectError> {
        match (&self.root, path) {
            (Root::Table { set, .. }, []) => Ok((set.clone(), None)),
            (Root::Service(list), [name]) => list
                .iter()
                .find(|e| e.name == *name && !e.singleton)
                .map(|e| (e.name.clone(), Some(e.url.clone())))
                .ok_or_else(|| source(format!("OData.Feed: the service has no entity set `{name}`"))),
            _ => Err(source(format!("OData.Feed: nothing at {}", path.join(" › ")))),
        }
    }

    fn properties(&mut self, set: &str) -> Result<Vec<Property>, ConnectError> {
        let m = self.metadata()?;
        let mut props = m.set(set).map(|s| s.columns.clone()).ok_or_else(|| {
            net(format!(
                "OData.Feed: the metadata does not describe the entity set `{set}`"
            ))
        })?;
        if let Some(extra) = self.annotated.get(set) {
            let added: Vec<Property> = extra
                .iter()
                .filter(|a| props.iter().any(|p| p.name == a.property))
                .filter(|a| !props.iter().any(|p| p.name == a.column))
                .map(|a| Property {
                    name: a.column.clone(),
                    edm: "Edm.String".into(),
                    ty: RemoteType::Text,
                    shape: csdl::Shape::Primitive,
                })
                .collect();
            props.extend(added);
        }
        let ty = self.metadata()?.set(set).map(|s| s.entity_type.clone());
        let open = |m: &Metadata| ty.is_some_and(|t| m.entities.get(&t).is_some_and(|t| t.open));
        if self.opts.more_columns && open(self.metadata()?) && !props.iter().any(|p| p.name == MORE) {
            props.push(Property {
                name: MORE.into(),
                edm: "Edm.Untyped".into(),
                ty: RemoteType::Record,
                shape: csdl::Shape::Undeclared,
            });
        }
        if self.sorted {
            props.sort_by(|a, b| a.name.cmp(&b.name));
        }
        Ok(props)
    }

    /// The annotation columns of `set`.
    fn annotated_of(&self, set: &str) -> &[Annotated] {
        self.annotated.get(set).map(Vec::as_slice).unwrap_or_default()
    }

    /// Whether `column` is no property of the service: the undeclared fields, or an annotation.
    fn is_made(&self, column: &str) -> bool {
        (self.opts.more_columns && column == MORE)
            || self.annotated.values().flatten().any(|a| a.column == column)
    }

    /// `q` as sent: an annotation column selects its property.
    fn sent(&self, set: &str, q: &RemoteQuery) -> RemoteQuery {
        let ann = self.annotated_of(set);
        let mut out = q.clone();
        if let Some(cols) = &mut out.columns
            && !ann.is_empty()
        {
            let mut mapped: Vec<String> = Vec::with_capacity(cols.len());
            for c in cols.iter() {
                let name = ann
                    .iter()
                    .find(|a| a.column == *c)
                    .map_or(c.as_str(), |a| a.property.as_str());
                if !mapped.iter().any(|m| m == name) {
                    mapped.push(name.to_string());
                }
            }
            *cols = mapped;
        }
        out
    }
}

/// The custom query options of `query` (without `$expand`).
fn custom(query: &[(String, String)]) -> Vec<(String, String)> {
    query.iter().filter(|(k, _)| k != EXPAND).cloned().collect()
}

/// `q` with its navigation columns out of `$select` (they are not structural: an `$expand` or
/// their own URL reads them), and the key properties in when one was asked for (their URLs
/// follow from the key); no `$select` when nothing structural is left.
fn selected(q: &RemoteQuery, navigation: &[String], keys: &[String]) -> RemoteQuery {
    let mut out = q.clone();
    if let Some(cols) = &mut out.columns
        && cols.iter().any(|c| navigation.contains(c))
    {
        cols.retain(|c| !navigation.contains(c));
        for k in keys {
            if !cols.contains(k) {
                cols.push(k.clone());
            }
        }
        if cols.is_empty() {
            out.columns = None;
        }
    }
    out
}

fn with_header(headers: &[(String, String)], name: &str, value: &str) -> Vec<(String, String)> {
    let mut h: Vec<(String, String)> = headers
        .iter()
        .filter(|(n, _)| !n.eq_ignore_ascii_case(name))
        .cloned()
        .collect();
    h.push((name.to_string(), value.to_string()));
    h
}

pub(crate) fn check_status(r: &http::Response, url: &str) -> Result<(), ConnectError> {
    if (200..300).contains(&r.status) {
        return Ok(());
    }
    let message = error_message(&r.body)
        .map(|m| format!(": {m}"))
        .unwrap_or_default();
    let text = format!(
        "OData.Feed: {} answered {} {}{message}",
        http::clip(url),
        r.status,
        r.reason
    );
    if matches!(r.status, 401 | 403 | 407) {
        return Err(ConnectError::new(
            ConnectErrorKind::Credentials,
            format!("{text}. Set the feed's credentials in Data source settings (source.credentials)"),
        ));
    }
    Err(source(text))
}

pub(crate) fn get_json(client: &Client, opts: &Options, url: &str) -> Result<Value, ConnectError> {
    let resp = client.send_with(&json_request(opts, url), usize::MAX, Handling::default())?;
    check_status(&resp, url)?;
    parse_payload(&resp.body, url)
}

fn json_request(opts: &Options, url: &str) -> Request {
    let mut headers = with_header(&opts.headers, "Accept", ACCEPT_JSON);
    headers.push(("OData-MaxVersion".into(), "4.0".into()));
    headers.push(("MaxDataServiceVersion".into(), "3.0".into()));
    if opts.omit_nulls {
        // (a property that is not there reads as null, whether the service follows or not)
        headers.push(("Prefer".into(), "omit-values=nulls".into()));
    }
    Request {
        url: url.to_string(),
        headers,
        body: None,
        timeout: opts.timeout,
        api_key_name: None,
    }
}

/// The entity at `url` (a single-valued navigation property's): `None` when the service
/// answers 204 No Content (no related entity, OData v4 *Part 1: Protocol*, §11.2.7).
pub(crate) fn get_entity(client: &Client, opts: &Options, url: &str) -> Result<Option<Value>, ConnectError> {
    let resp = client.send_with(&json_request(opts, url), usize::MAX, Handling::default())?;
    if resp.status == 204 {
        return Ok(None);
    }
    check_status(&resp, url)?;
    entity(&resp.body, url).map(Some)
}

/// The entity of an answer read at `url`.
fn entity(body: &[u8], url: &str) -> Result<Value, ConnectError> {
    let entity = parse_payload(body, url)?;
    stopped(&entity, url)?;
    Ok(entity)
}

/// What the document `doc` at `url` is, by its context `ctx` (OData v4 *Part 1: Protocol*,
/// 10 *Context URL*).
fn document(doc: Value, ctx: Option<&str>, url: &str) -> Result<Root, ConnectError> {
    let Some((_, fragment)) = ctx.and_then(|c| c.split_once('#')) else {
        return Ok(Root::Service(entries(&doc, url)?));
    };
    // `Products`, `Products(ID,Name)`, `Products/$entity`, `Products(1)/Name`, `Edm.Int32`
    let steps = odata_nav::steps(fragment);
    let set = steps.first().cloned().unwrap_or_default();
    // `Products(1)/Name`, `Me/Home`: a property; `Orders(1)/Lines`: entities that live in another one,
    // whose set (`Orders`) does not describe them
    let within = steps.iter().skip(1).any(|s| odata_nav::is_property(s));
    let typed = fragment.starts_with("Edm.") || fragment.starts_with("Collection(");
    if within || typed {
        if doc.get("value").is_some() && next_link(&doc).is_some() {
            return Err(unsupported(format!(
                "OData.Feed: {} has more than one page of values, which bicraft does not read: read them \
                 through the navigation property of their entity",
                http::clip(url)
            )));
        }
        return Ok(Root::Value(Single::Property {
            fragment: fragment.to_string(),
            doc,
        }));
    }
    // an entity is the document itself; a singleton's context is only its name (`Me`)
    let entity = fragment.ends_with("/$entity") || doc.get("value").is_none();
    if entity && !set.is_empty() {
        return Ok(Root::Value(Single::Entity { set, entity: doc }));
    }
    if set.is_empty() {
        return Err(net(format!(
            "OData.Feed: {} is neither a service document nor an entity set",
            http::clip(url)
        )));
    }
    Ok(Root::Table { set, first: doc })
}

/// The domains of Dataverse environments (Microsoft Learn, *Power Platform and Dynamics 365
/// datacenter regions*).
const DATAVERSE: [&str; 4] = [
    ".dynamics.com",
    ".dynamics.cn",
    ".microsoftdynamics.us",
    ".microsoftdynamics.de",
];

/// Whether the service at `url` counts all the rows it has: Dataverse stops at 5,000, or 500 for an
/// elastic table, and answers that number (Microsoft Learn, *Count table rows*).
fn counts_every_row(url: &str) -> bool {
    let host = http::origin(url);
    let host = host.strip_suffix(":443").unwrap_or(&host);
    !DATAVERSE.iter().any(|d| host.ends_with(d))
}

/// A raw value: a whole number (`$count`), else its text.
fn plain(body: &[u8]) -> Result<RemoteValue, ConnectError> {
    let text = std::str::from_utf8(body).map_err(|_| net("OData.Feed: a raw value is not UTF-8 text"))?;
    let text = text.trim_start_matches('\u{feff}');
    Ok(text
        .trim()
        .parse()
        .map_or_else(|_| RemoteValue::Text(text.to_string()), RemoteValue::Int))
}

/// A response body from `url` in any format a service may answer with (JSON light, verbose
/// JSON, Atom XML), as JSON light.
pub fn parse_payload(body: &[u8], url: &str) -> Result<Value, ConnectError> {
    if crate::legacy::is_xml(body) {
        return crate::legacy::from_atom(body, url).map_err(|e| net(format!("OData.Feed: {e}")));
    }
    match parse_json(body) {
        Ok(v) => Ok(crate::legacy::from_verbose(v, url)),
        Err(e) => Err(error_at_end(body).map_or(e, |m| interrupted(url, &m))),
    }
}

/// A JSON response body.
pub fn parse_json(body: &[u8]) -> Result<Value, ConnectError> {
    let body = body.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(body);
    serde_json::from_slice(body).map_err(|e| net(format!("OData.Feed: the response is not JSON: {e}")))
}

/// The entity sets and singletons of a service document (its function imports come from
/// `$metadata`).
fn entries(doc: &Value, feed: &str) -> Result<Vec<Entry>, ConnectError> {
    let Some(list) = doc.get("value").and_then(Value::as_array) else {
        return Err(net(format!(
            "OData.Feed: {} did not return a service document",
            http::clip(feed)
        )));
    };
    let mut out = Vec::new();
    for e in list.iter().take(bicraft_data::m::navigate::MAX_ITEMS) {
        let kind = e.get("kind").and_then(Value::as_str).unwrap_or("EntitySet");
        if kind != "EntitySet" && kind != "Singleton" {
            continue;
        }
        let (Some(name), Some(url)) = (
            e.get("name").and_then(Value::as_str),
            e.get("url").and_then(Value::as_str),
        ) else {
            continue;
        };
        let url = if url.starts_with("http://") || url.starts_with("https://") {
            let Some(url) = http::on_origin(&http::escape(url), feed) else {
                continue;
            };
            url
        } else {
            http::join_path(&base(feed), url)
        };
        out.push(Entry {
            name: name.to_string(),
            url,
            singleton: kind == "Singleton",
        });
    }
    Ok(out)
}

/// A literal in the OData URL syntax (v2 and v3 have no date type: a date is a `datetime`).
/// A `datetimezone` is a v4 `dateTimeOffset` (v2/v3 `datetimeoffset'…'`), its offset kept; a
/// `datetime` exists only in v2 and v3 (`datetime'…'`): [`Feed`] folds none into a v4 filter.
pub(crate) fn literal(l: &Literal, legacy: bool) -> String {
    match l {
        Literal::Logical(b) => b.to_string(),
        Literal::Int(i) => i.to_string(),
        Literal::Text(t) => format!("'{}'", t.replace('\'', "''")),
        Literal::Date { year, month, day } if legacy => {
            format!("datetime'{year:04}-{month:02}-{day:02}T00:00:00'")
        }
        Literal::Date { year, month, day } => format!("{year:04}-{month:02}-{day:02}"),
        Literal::DateTime {
            year,
            month,
            day,
            millis,
            offset_minutes,
        } => {
            let at = format!("{year:04}-{month:02}-{day:02}T{}", clock(*millis));
            match offset_minutes {
                None => format!("datetime'{at}'"),
                Some(o) if legacy => format!("datetimeoffset'{at}{}'", zone(*o)),
                Some(o) => format!("{at}{}", zone(*o)),
            }
        }
        // v4 only: a v2 or v3 `Edm.Time` property is a duration
        Literal::Time(ms) => clock(*ms),
        // (never built for OData: `Source::folds_fractions` is not said)
        Literal::Fraction { digits, .. } => digits.clone(),
        Literal::Duration(ms) if legacy => format!("time'{}'", iso_duration(*ms)),
        Literal::Duration(ms) => format!("duration'{}'", iso_duration(*ms)),
    }
}

/// A duration in the `dayTimeDuration` form of XML Schema: `P1DT2H3M4.005S`, `-PT5M`, `PT0S`.
fn iso_duration(ms: i64) -> String {
    let sign = if ms < 0 { "-" } else { "" };
    let all = ms.unsigned_abs();
    let (s, ms) = (all / 1000, all % 1000);
    let (d, h, m, s) = (s / 86_400, s / 3600 % 24, s / 60 % 60, s % 60);
    let days = if d > 0 { format!("{d}D") } else { String::new() };
    let mut time = String::new();
    if h > 0 {
        time.push_str(&format!("{h}H"));
    }
    if m > 0 {
        time.push_str(&format!("{m}M"));
    }
    if ms > 0 {
        time.push_str(&format!("{s}.{ms:03}S"));
    } else if s > 0 || all == 0 {
        time.push_str(&format!("{s}S"));
    }
    let t = if time.is_empty() { "" } else { "T" };
    format!("{sign}P{days}{t}{time}")
}

/// Milliseconds since midnight as `hh:mm:ss`, then `.fff` when they are not whole seconds.
fn clock(millis: u32) -> String {
    let (s, ms) = (millis / 1000, millis % 1000);
    let hms = format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    if ms == 0 { hms } else { format!("{hms}.{ms:03}") }
}

/// An offset from UTC as `Z` or `±hh:mm`.
fn zone(minutes: i16) -> String {
    if minutes == 0 {
        return "Z".into();
    }
    let sign = if minutes < 0 { '-' } else { '+' };
    let m = minutes.unsigned_abs();
    format!("{sign}{:02}:{:02}", m / 60, m % 60)
}

/// Whether `p` compares a column with a `datetime` (no offset): a v4 service has no such type.
fn compares_local_datetime(p: &Pred) -> bool {
    let local = |l: &Literal| {
        matches!(
            l,
            Literal::DateTime {
                offset_minutes: None,
                ..
            }
        )
    };
    match p {
        Pred::Compare { value, .. } => local(value),
        Pred::In { values, .. } => values.iter().any(local),
        Pred::And(v) | Pred::Or(v) => v.iter().any(compares_local_datetime),
        Pred::Collated { pred, .. } => compares_local_datetime(pred),
        Pred::Not(p) => compares_local_datetime(p),
        Pred::IsNull(_)
        | Pred::NotNull(_)
        | Pred::AnyCase { .. }
        | Pred::Among { .. }
        | Pred::Columns { .. } => false,
    }
}

fn op(o: CmpOp) -> &'static str {
    match o {
        CmpOp::Eq => "eq",
        CmpOp::Ne => "ne",
        CmpOp::Lt => "lt",
        CmpOp::Le => "le",
        CmpOp::Gt => "gt",
        CmpOp::Ge => "ge",
    }
}

/// A row filter as a `$filter` expression. OData compares with `null` as M does: `eq` and the
/// order comparisons never match a null value, `ne` does.
pub fn filter(p: &Pred) -> String {
    filter_for(p, false)
}

/// [`filter`] for a v4 service, or a v2/v3 one (`legacy`).
pub fn filter_for(p: &Pred, legacy: bool) -> String {
    match p {
        Pred::Compare { column, op: o, value } => {
            format!("{column} {} {}", op(*o), literal(value, legacy))
        }
        Pred::IsNull(c) => format!("{c} eq null"),
        Pred::NotNull(c) => format!("{c} ne null"),
        Pred::In { column, values } => {
            let any: Vec<String> = values
                .iter()
                .map(|v| format!("{column} eq {}", literal(v, legacy)))
                .collect();
            format!("({})", any.join(" or "))
        }
        // never built for OData: its columns carry no binary collation
        Pred::Collated { pred, .. } => filter_for(pred, legacy),
        // never built either: `Source::folds_any_case`, `Source::folds_not` and `Source::folds_columns` are not said
        Pred::AnyCase { .. } | Pred::Among { .. } | Pred::Columns { .. } => "false".into(),
        Pred::Not(p) => format!("not ({})", filter_for(p, legacy)),
        Pred::And(parts) => parts
            .iter()
            .map(|p| format!("({})", filter_for(p, legacy)))
            .collect::<Vec<_>>()
            .join(" and "),
        // OData's comparisons never match a null, so its `or` keeps the rows M's does
        Pred::Or(parts) => parts
            .iter()
            .map(|p| format!("({})", filter_for(p, legacy)))
            .collect::<Vec<_>>()
            .join(" or "),
    }
}

/// Whether `p` compares with null a column of `of`.
fn tests_null(p: &Pred, of: &impl Fn(&str) -> bool) -> bool {
    match p {
        Pred::IsNull(c) | Pred::NotNull(c) => of(c),
        Pred::And(v) | Pred::Or(v) => v.iter().any(|p| tests_null(p, of)),
        Pred::Collated { pred, .. } | Pred::Not(pred) => tests_null(pred, of),
        Pred::Compare { .. }
        | Pred::In { .. }
        | Pred::AnyCase { .. }
        | Pred::Among { .. }
        | Pred::Columns { .. } => false,
    }
}

/// Whether `p` compares only `properties` (in any case) with `lt le eq ge gt`, joined by `and`
/// ([`Feed::filter_only`]).
fn accepted(p: &Pred, properties: &[&str]) -> bool {
    match p {
        Pred::Compare { column, op, .. } => {
            !matches!(op, CmpOp::Ne) && properties.iter().any(|n| n.eq_ignore_ascii_case(column))
        }
        Pred::And(parts) => parts.iter().all(|p| accepted(p, properties)),
        Pred::IsNull(_)
        | Pred::NotNull(_)
        | Pred::In { .. }
        | Pred::Or(_)
        | Pred::Not(_)
        | Pred::AnyCase { .. }
        | Pred::Among { .. }
        | Pred::Columns { .. }
        | Pred::Collated { .. } => false,
    }
}

/// The system query options of a folded query.
pub fn system_options(q: &RemoteQuery) -> Vec<(String, String)> {
    system_options_for(q, false)
}

/// [`system_options`] for a v4 service, or a v2/v3 one (`legacy`).
pub fn system_options_for(q: &RemoteQuery, legacy: bool) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(cols) = &q.columns {
        out.push(("$select".to_string(), cols.join(",")));
    }
    if !q.filter.is_empty() {
        let parts: Vec<String> = q.filter.iter().map(|p| filter_for(p, legacy)).collect();
        let text = if parts.len() == 1 {
            parts.concat()
        } else {
            parts
                .iter()
                .map(|p| format!("({p})"))
                .collect::<Vec<_>>()
                .join(" and ")
        };
        out.push(("$filter".to_string(), text));
    }
    if !q.sort.is_empty() {
        let keys: Vec<String> = q
            .sort
            .iter()
            .map(|SortKey { column, descending }| {
                if *descending {
                    format!("{column} desc")
                } else {
                    column.clone()
                }
            })
            .collect();
        out.push(("$orderby".to_string(), keys.join(",")));
    }
    if let Some(n) = q.limit {
        out.push(("$top".to_string(), n.to_string()));
    }
    out
}

pub(crate) fn column(p: &Property) -> RemoteColumn {
    RemoteColumn {
        name: p.name.clone(),
        ty: p.ty,
        // texts: the service's collation is unknown; singles: M compares doubles; a duration has
        // no type of its own
        comparable: matches!(p.shape, csdl::Shape::Duration)
            || !matches!(
                p.ty,
                RemoteType::Text
                    | RemoteType::Single
                    | RemoteType::Binary
                    | RemoteType::Any
                    | RemoteType::Record
                    | RemoteType::Table
            ),
        padded_text: false,
        binary_collation: None,
    }
}

impl Feed {
    /// The singletons of the service document that `$metadata` describes, with their URLs and
    /// entity types.
    fn singletons(&mut self) -> Result<Vec<(String, String, String)>, ConnectError> {
        let Root::Service(list) = &self.root else {
            return Ok(Vec::new());
        };
        let listed: Vec<Entry> = list.iter().filter(|e| e.singleton).cloned().collect();
        if listed.is_empty() {
            return Ok(Vec::new());
        }
        let m = self.metadata()?;
        Ok(listed
            .into_iter()
            .filter_map(|e| {
                let ty = m.singleton(&e.name)?.entity_type.clone();
                m.entities.contains_key(&ty).then_some((e.name, e.url, ty))
            })
            .collect())
    }
}

impl Feed {
    /// The function imports as the navigation table lists them: each overload, or one function for all those
    /// of a name (`FunctionOverloads`).
    fn functions(&mut self) -> Result<Vec<csdl::FunctionImport>, ConnectError> {
        let apart = self.opts.function_overloads.unwrap_or(!self.legacy);
        let all = &self.metadata()?.functions;
        if apart {
            return Ok(all.clone());
        }
        let mut names: Vec<&str> = Vec::new();
        let mut of: HashMap<&str, Vec<&csdl::FunctionImport>> = HashMap::new();
        for f in all {
            let same = of.entry(&f.name).or_default();
            if same.is_empty() {
                names.push(&f.name);
            }
            same.push(f);
        }
        Ok(names
            .into_iter()
            .filter_map(|n| odata_nav::union(of.get(n)?))
            .collect())
    }
}

/// The `Signature` of a function import's navigation entry: its M function type
/// (`function (Rating as number, optional Name as nullable text) as table`).
fn signature(f: &csdl::FunctionImport) -> String {
    let params: Vec<String> = f
        .params
        .iter()
        .map(|p| {
            let ty = match p.edm.as_str() {
                "Edm.Duration" | "Edm.Time" => "duration",
                _ => odata_nav::type_name(p.ty.unwrap_or(RemoteType::Any)),
            };
            let nullable = if p.nullable && ty != "any" {
                "nullable "
            } else {
                ""
            };
            let optional = if p.optional { "optional " } else { "" };
            format!("{optional}{} as {nullable}{ty}", p.name)
        })
        .collect();
    format!(
        "function ({}) as {}",
        params.join(", "),
        odata_nav::type_name(odata_nav::returns(&f.returns))
    )
}

impl Source for Feed {
    /// An action import named alone (`Source{[Name = "Reset"]}`) is refused by name: an action
    /// changes the service's data, and a query does not run it.
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        _: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        let Root::Service(list) = &self.root else {
            return Ok(None);
        };
        if !path.is_empty() || list.iter().any(|e| e.name == name) {
            return Ok(None);
        }
        if self.metadata()?.actions.iter().any(|a| a == name) {
            // a bound action is named after what it is bound to: `Orders/Sales.Close`
            let what = if name.contains('/') {
                "action"
            } else {
                "action import"
            };
            return Err(source(format!(
                "OData.Feed: `{name}` is an {what}: an action changes the service's data, and a query does not run it"
            )));
        }
        Ok(None)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        let Root::Service(list) = &self.root else {
            return Err(source(format!(
                "OData.Feed: nothing to list at {}",
                path.join(" › ")
            )));
        };
        if !path.is_empty() {
            return Err(source(format!(
                "OData.Feed: nothing to list at {}",
                path.join(" › ")
            )));
        }
        let entry = |name: &str, kind: &str, leaf: bool, signature: String| NavEntry {
            name: name.to_string(),
            kind: kind.to_string(),
            leaf,
            fields: vec![("Signature".into(), signature)],
        };
        let mut out: Vec<NavEntry> = list
            .iter()
            .filter(|e| !e.singleton)
            .map(|e| entry(&e.name, "Table", true, "table".into()))
            .collect();
        for (name, _, _) in self.singletons()? {
            out.push(entry(&name, RECORD, false, "record".into()));
        }
        // the function imports come from `$metadata`
        for f in self.functions()? {
            out.push(entry(&f.name, FUNCTION, false, signature(&f)));
        }
        out.truncate(bicraft_data::m::navigate::MAX_ITEMS);
        Ok(out)
    }

    /// A singleton's entity (a record read when used) or a function import (an M function).
    fn item(&mut self, parent: &[String], entry: &NavEntry) -> Result<Option<NavData>, ConnectError> {
        if !parent.is_empty() || !matches!(self.root, Root::Service(_)) {
            return Ok(None);
        }
        match entry.kind.as_str() {
            RECORD => {
                let Some((_, url, ty)) = self.singletons()?.into_iter().find(|s| s.0 == entry.name) else {
                    return Ok(None);
                };
                let svc = self.service()?;
                Ok(Some(NavData::Value(odata_nav::singleton(svc, url, ty))))
            }
            FUNCTION => {
                let sig = entry.fields.first().map(|(_, v)| v.as_str());
                let mut all = self.functions()?.into_iter();
                let Some(f) = all.find(|f| f.name == entry.name && Some(signature(f).as_str()) == sig) else {
                    return Ok(None);
                };
                let svc = self.service()?;
                let root = match &self.root {
                    Root::Service(_) => base(&self.opts.url),
                    Root::Table { .. } | Root::Value(_) => return Ok(None),
                };
                Ok(Some(NavData::Function(Lazy(Arc::new(odata_nav::Function::new(
                    svc, f, root,
                ))))))
            }
            _ => Ok(None),
        }
    }

    fn may_hold_binary(&self) -> bool {
        true
    }

    fn fields(&self, _: &[String]) -> &'static [&'static str] {
        &["Signature"]
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let (set, _) = self.set_at(path)?;
        Ok(self.properties(&set)?.iter().map(column).collect())
    }

    /// The navigation, complex and collection properties, which had no column before G69: a
    /// model load leaves them out, so an entity set loads the columns it loaded before.
    fn structured(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let (set, _) = self.set_at(path)?;
        Ok(self
            .properties(&set)?
            .into_iter()
            .filter(|p| !matches!(p.shape, csdl::Shape::Primitive | csdl::Shape::Duration))
            .map(|p| p.name)
            .collect())
    }

    /// The `Edm.Duration` (v2/v3 `Edm.Time`) properties: typed `duration`, loaded as Power Query
    /// loads a duration.
    fn durations(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let (set, _) = self.set_at(path)?;
        Ok(self
            .properties(&set)?
            .into_iter()
            .filter(|p| matches!(p.shape, csdl::Shape::Duration))
            .map(|p| p.name)
            .collect())
    }

    fn folds_sort(&self) -> bool {
        self.filter_only.is_none()
    }

    /// A `datetimezone` column is an `Edm.DateTimeOffset` property, a `datetime` one a v2/v3
    /// `Edm.DateTime`: both compare by value as M does (a `datetimezone` by its UTC instant).
    fn folds_datetime(&self) -> bool {
        true
    }

    fn folds_filter(&self, pred: &Pred) -> bool {
        self.filter_only.is_none_or(|props| accepted(pred, props))
            && (self.legacy || !compares_local_datetime(pred))
            && !tests_null(pred, &|c| self.is_made(c))
    }

    fn root_is_table(&self) -> bool {
        matches!(self.root, Root::Table { .. })
    }

    fn root_value(&mut self) -> Result<Option<RemoteValue>, ConnectError> {
        let (set, entity) = match &self.root {
            Root::Value(Single::Plain(v)) => return Ok(Some(v.clone())),
            Root::Value(Single::Property { fragment, doc }) => {
                let (fragment, doc) = (fragment.clone(), doc.clone());
                // (a service that does not give its metadata: the value as JSON has it)
                let svc = self.service().ok();
                let url = self.opts.url.clone();
                return odata_nav::value_at(&doc, &fragment, svc.as_ref(), url).map(Some);
            }
            Root::Value(Single::Entity { set, entity }) => (set.clone(), entity.clone()),
            _ => return Ok(None),
        };
        let svc = self.service()?;
        let ty = svc.metadata.set(&set).map(|s| s.entity_type.clone()).or_else(|| {
            let s = svc.metadata.singleton(&set)?;
            Some(s.entity_type.clone())
        });
        let ty = ty.ok_or_else(|| {
            net(format!(
                "OData.Feed: the metadata does not describe the entity set `{set}`"
            ))
        })?;
        let url = self.opts.url.clone();
        odata_nav::entity_value(&entity, &ty, &svc, url).map(Some)
    }

    /// `<set>/$count` with the filter (OData v4 *Part 2: URL Conventions*, 4.8; v2 and v3 have it
    /// too). A service without it answers an error, or anything else: the rows are then read. So are
    /// those of a service whose counts are capped ([`counts_every_row`]).
    fn count(&mut self, q: &RemoteQuery) -> Result<Option<u64>, ConnectError> {
        let (set, Some(url)) = self.set_at(&q.table)? else {
            return Ok(None);
        };
        if !counts_every_row(&url) {
            return Ok(None);
        }
        let plain = RemoteQuery {
            table: q.table.clone(),
            filter: q.filter.clone(),
            ..RemoteQuery::default()
        };
        let mut pairs = self.pairs(&set, &plain)?;
        pairs.retain(|(k, _)| k != EXPAND);
        let url = http::with_query(&http::join_path(&url, "$count"), &pairs);
        let mut r = json_request(&self.opts, &url);
        r.headers = with_header(&r.headers, "Accept", "text/plain");
        let resp = match self.client.send(&r, 1 << 16, false) {
            Err(e) if e.kind == ConnectErrorKind::Limit => return Ok(None),
            resp => resp?,
        };
        if !(200..300).contains(&resp.status) {
            return Ok(None);
        }
        let Ok(RemoteValue::Int(n)) = self::plain(&resp.body) else {
            return Ok(None);
        };
        Ok(u64::try_from(n).ok().map(|n| q.limit.map_or(n, |l| n.min(l))))
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let (set, url) = self.set_at(&q.table)?;
        Ok(Some(match url {
            Some(u) => {
                let pairs = self.pairs(&set, q)?;
                http::with_query(&u, &pairs)
            }
            // an entity-set URL given to OData.Feed: sent as it is
            None => http::with_query(&self.opts.url, &self.opts.query),
        }))
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let (set, url) = self.set_at(&q.table)?;
        let props = self.properties(&set)?;
        let wanted: Vec<Property> = match &q.columns {
            None => props.clone(),
            Some(names) => names
                .iter()
                .map_while(|n| props.iter().find(|p| p.name == *n).cloned())
                .collect(),
        };
        let columns: Vec<RemoteColumn> = wanted.iter().map(column).collect();
        let incomplete = q.columns.as_ref().is_some_and(|n| n.len() != wanted.len());
        if incomplete || q.limit == Some(0) {
            // a column the set does not have (the evaluator says which), or no rows asked for
            return Ok(RemoteRows {
                columns,
                rows: Vec::new(),
            });
        }
        let ann = self.annotated_of(&set).to_vec();
        let svc = self.service()?;
        let entity_type = svc
            .metadata
            .set(&set)
            .map(|s| s.entity_type.clone())
            .unwrap_or_default();
        let place = odata_nav::Place {
            collection: Some(url.as_deref().unwrap_or(&self.opts.url).to_string()),
            links: 0,
        };
        // the collection values of the rows read share the row cap
        let mut budget = max_rows;
        let (first, mut at) = match (&self.root, url) {
            (_, Some(u)) => {
                let pairs = self.pairs(&set, q)?;
                let u = http::with_query(&u, &pairs);
                (get_json(&self.client, &self.opts, &u)?, u)
            }
            (Root::Table { first, .. }, None) => (first.clone(), self.opts.url.clone()),
            (Root::Service(_) | Root::Value(_), None) => {
                return Err(source("OData.Feed: the service document is not a table"));
            }
        };
        let mut seen = std::collections::HashSet::new();
        let limit = q
            .limit
            .and_then(|l| usize::try_from(l).ok())
            .unwrap_or(usize::MAX);
        let mut rows = Vec::new();
        let mut page = first;
        let mut pages = 0usize;
        loop {
            pages = pages.saturating_add(1);
            stopped(&page, &at)?;
            let values = page.get("value").and_then(Value::as_array).ok_or_else(|| {
                net(format!(
                    "OData.Feed: the entity set `{set}` did not return a list of entities"
                ))
            })?;
            for e in values {
                if rows.len() >= limit {
                    break;
                }
                if rows.len() >= max_rows {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("OData.Feed: the entity set `{set}` has more than {max_rows} rows"),
                    ));
                }
                let obj = e
                    .as_object()
                    .ok_or_else(|| net("OData.Feed: an entity is not a JSON object"))?;
                if ann.is_empty() {
                    rows.push(odata_nav::entity_row(
                        obj,
                        &entity_type,
                        &wanted,
                        &svc,
                        &place,
                        &mut budget,
                    )?);
                } else {
                    // an annotation column reads its property's annotation
                    let mut obj = obj.clone();
                    for a in &ann {
                        let v = obj
                            .get(&format!("{}@{}", a.property, a.annotation))
                            .cloned()
                            .unwrap_or(Value::Null);
                        obj.insert(a.column.clone(), v);
                    }
                    rows.push(odata_nav::entity_row(
                        &obj,
                        &entity_type,
                        &wanted,
                        &svc,
                        &place,
                        &mut budget,
                    )?);
                }
            }
            if rows.len() >= limit {
                break;
            }
            let what = format!("`{set}`");
            let Some(next) = odata_nav::next_page(next_link(&page), &at, &self.opts.url, &what)? else {
                break;
            };
            if !seen.insert(next.clone()) {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!(
                        "OData.Feed: the pages of `{set}` link back to {}",
                        http::clip(&next)
                    ),
                ));
            }
            if pages >= self.client.settings().max_pages {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("OData.Feed: the entity set `{set}` has more than {pages} pages"),
                ));
            }
            page = get_json(&self.client, &self.opts, &next)?;
            at = next;
        }
        Ok(RemoteRows { columns, rows })
    }
}

/// The rows of one page of an entity set (a response body), and its next link (the readers the
/// fuzz targets exercise).
pub fn page_rows(
    body: &[u8],
    columns: &[Property],
) -> Result<(Vec<Vec<RemoteValue>>, Option<String>), ConnectError> {
    let page = parse_payload(body, "http://localhost/feed/Set")?;
    let values = page
        .get("value")
        .and_then(Value::as_array)
        .ok_or_else(|| net("OData.Feed: the page holds no list of entities"))?;
    let rows = values
        .iter()
        .map(|e| row(e, columns))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((rows, next_link(&page).map(str::to_string)))
}

/// One entity as a row of `columns` (a missing property is null).
pub fn row(e: &Value, columns: &[Property]) -> Result<Vec<RemoteValue>, ConnectError> {
    row_with(e, columns, &[])
}

/// [`row`], the columns of `ann` read from their property's annotation
/// (`<property>@<annotation>`).
pub fn row_with(
    e: &Value,
    columns: &[Property],
    ann: &[Annotated],
) -> Result<Vec<RemoteValue>, ConnectError> {
    let Some(obj) = e.as_object() else {
        return Err(net("OData.Feed: an entity is not a JSON object"));
    };
    columns
        .iter()
        .map(|p| {
            let key = match ann.iter().find(|a| a.column == p.name) {
                Some(a) => format!("{}@{}", a.property, a.annotation),
                None => p.name.clone(),
            };
            let v = obj.get(&key).unwrap_or(&Value::Null);
            value(v, p.ty).ok_or_else(|| {
                net(format!(
                    "OData.Feed: the value `{}` of the {} property `{}` does not read as its type",
                    http::clip(&v.to_string()),
                    p.edm,
                    p.name
                ))
            })
        })
        .collect()
}

/// A JSON property value as a value of M type `ty` (`None`: it does not read as one).
pub fn value(v: &Value, ty: RemoteType) -> Option<RemoteValue> {
    if v.is_null() {
        return Some(RemoteValue::Null);
    }
    Some(match ty {
        RemoteType::Text => RemoteValue::Text(v.as_str()?.to_string()),
        RemoteType::Logical => RemoteValue::Logical(match v {
            Value::Bool(b) => *b,
            // Atom and some v2 services write booleans as text
            Value::String(s) if s == "true" => true,
            Value::String(s) if s == "false" => false,
            _ => return None,
        }),

        RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64 => {
            let i = match v {
                Value::Number(n) => n.as_i64()?,
                Value::String(s) => s.trim().parse::<i64>().ok()?,
                _ => return None,
            };
            let ok = match ty {
                RemoteType::Int8 => i8::try_from(i).is_ok(),
                // Edm.Byte (0-255) and Edm.Int16
                RemoteType::Int16 => i16::try_from(i).is_ok(),
                RemoteType::Int32 => i32::try_from(i).is_ok(),
                _ => true,
            };
            if !ok {
                return None;
            }
            RemoteValue::Int(i)
        }
        RemoteType::Single | RemoteType::Double => RemoteValue::Double(match v {
            Value::Number(n) => n.as_f64()?,
            Value::String(s) => match s.as_str() {
                "INF" => f64::INFINITY,
                "-INF" => f64::NEG_INFINITY,
                "NaN" => f64::NAN,
                other => other.trim().parse::<f64>().ok()?,
            },
            _ => return None,
        }),
        RemoteType::Decimal => match v {
            Value::Number(n) => RemoteValue::Decimal(n.to_string()),
            Value::String(s) if s.trim().parse::<f64>().is_ok_and(f64::is_finite) => {
                RemoteValue::Decimal(s.trim().to_string())
            }
            _ => return None,
        },
        RemoteType::Date => {
            let (year, month, day) = date(v.as_str()?)?;
            RemoteValue::Date { year, month, day }
        }
        RemoteType::DateTime => {
            let s = v.as_str()?;
            let (year, month, day, millis, below) =
                match s.strip_prefix("/Date(").and_then(|r| r.strip_suffix(")/")) {
                    // `/Date(ms)/` or `/Date(ms+offset)/`: ms are UTC, the offset only informs
                    Some(ms) => {
                        let sign = usize::from(ms.starts_with('-'));
                        let end = ms
                            .get(sign..)
                            .and_then(|b| b.find(['+', '-']))
                            .map_or(ms.len(), |i| i + sign);
                        let (y, m, dd, ms) = from_unix_ms(ms.get(..end)?)?;
                        (y, m, dd, ms, 0)
                    }
                    None => {
                        let (d, t) = s.split_once('T')?;
                        let (y, m, dd) = date(d)?;
                        let t = t.trim_end_matches('Z');
                        (y, m, dd, time(t)?, ticks_below(t))
                    }
                };
            RemoteValue::DateTime {
                year,
                month,
                day,
                millis,
            }
            .finer(below)
        }
        RemoteType::DateTimeZone => {
            let s = v.as_str()?;
            let (d, t) = s.split_once('T')?;
            let (year, month, day) = date(d)?;
            let (t, offset) = if let Some(t) = t.strip_suffix('Z') {
                (t, 0i16)
            } else {
                let at = t.rfind(['+', '-'])?;
                let (t, o) = t.split_at(at);
                let sign: i16 = if o.starts_with('-') { -1 } else { 1 };
                let (h, m) = o.get(1..)?.split_once(':')?;
                let (h, m) = (two(h)?, two(m)?);
                (t, sign * (i16::from(h) * 60 + i16::from(m)))
            };
            RemoteValue::DateTimeZone {
                year,
                month,
                day,
                millis: time(t)?,
                offset_minutes: offset,
            }
            .finer(ticks_below(t))
        }
        RemoteType::Time => {
            let t = v.as_str()?;
            RemoteValue::Time { millis: time(t)? }.finer(ticks_below(t))
        }
        RemoteType::Binary => RemoteValue::Binary(bicraft_env::encode::unbase64(v.as_str()?)?),
        RemoteType::Any | RemoteType::Record | RemoteType::Table => return None,
    })
}

fn two(s: &str) -> Option<u8> {
    if s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}

/// `YYYY-MM-DD` (a year of four or more digits, maybe negative).
pub fn date(s: &str) -> Option<(i32, u8, u8)> {
    let (neg, body) = match s.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, s),
    };
    let mut it = body.split('-');
    let (y, m, d) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() || y.len() < 4 || y.len() > 6 || !y.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let y: i32 = y.parse().ok()?;
    let (m, d) = (two(m)?, two(d)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((if neg { -y } else { y }, m, d))
}

/// `hh:mm[:ss[.fraction]]` in milliseconds (the fraction cut to milliseconds).
pub fn time(s: &str) -> Option<u32> {
    let mut it = s.split(':');
    let h = u32::from(two(it.next()?)?);
    let m = u32::from(two(it.next()?)?);
    let (sec, ms) = match it.next() {
        None => (0, 0),
        Some(rest) => {
            let (sec, frac) = rest.split_once('.').unwrap_or((rest, ""));
            if !frac.bytes().all(|b| b.is_ascii_digit()) || frac.len() > 12 {
                return None;
            }
            let ms = frac
                .bytes()
                .chain(std::iter::repeat(b'0'))
                .take(3)
                .fold(0u32, |a, b| a * 10 + u32::from(b - b'0'));
            (u32::from(two(sec)?), ms)
        }
    };
    if it.next().is_some() || h > 23 || m > 59 || sec > 59 {
        return None;
    }
    Some(((h * 60 + m) * 60 + sec) * 1000 + ms)
}

/// An ISO 8601 day-time duration `[-]P[nD][T[nH][nM][n[.f]S]]` (an `Edm.Duration`, a v3
/// `Edm.Time`) in ticks of 100 ns (the fraction cut to them). Years and months, which have
/// no fixed length, do not read.
pub fn duration(s: &str) -> Option<i64> {
    let (neg, rest) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let rest = rest.strip_prefix('P')?;
    let (days, clock) = match rest.split_once('T') {
        Some((d, c)) => (d, Some(c)),
        None => (rest, None),
    };
    let mut ticks: i64 = 0;
    let mut any = false;
    if !days.is_empty() {
        let n = days.strip_suffix('D')?;
        if n.is_empty() || n.len() > 9 || !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        ticks = n.parse::<i64>().ok()?.checked_mul(864_000_000_000)?;
        any = true;
    }
    if let Some(mut c) = clock {
        if c.is_empty() {
            return None;
        }
        for (unit, scale) in [('H', 36_000_000_000i64), ('M', 600_000_000)] {
            if let Some(at) = c.find(unit) {
                let n = c.get(..at)?;
                if n.is_empty() || n.len() > 12 || !n.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                ticks = ticks.checked_add(n.parse::<i64>().ok()?.checked_mul(scale)?)?;
                c = c.get(at + 1..)?;
                any = true;
            }
        }
        if !c.is_empty() {
            let n = c.strip_suffix('S')?;
            let (whole, frac) = n.split_once('.').unwrap_or((n, ""));
            if whole.is_empty()
                || whole.len() > 12
                || frac.len() > 12
                || !whole.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let part = frac
                .bytes()
                .chain(std::iter::repeat(b'0'))
                .take(7)
                .fold(0i64, |a, b| a * 10 + i64::from(b - b'0'));
            ticks = ticks.checked_add(
                whole
                    .parse::<i64>()
                    .ok()?
                    .checked_mul(10_000_000)?
                    .checked_add(part)?,
            )?;
            any = true;
        }
    }
    if !any {
        return None;
    }
    Some(if neg { -ticks } else { ticks })
}

/// Milliseconds since 1970-01-01 UTC as a civil date and time of day.
fn from_unix_ms(ms: &str) -> Option<(i32, u8, u8, u32)> {
    let ms: i64 = ms.parse().ok()?;
    let days = ms.div_euclid(86_400_000);
    let of_day = u32::try_from(ms.rem_euclid(86_400_000)).ok()?;
    // days to civil (proleptic Gregorian), H. Hinnant's algorithm
    let z = days.checked_add(719_468)?;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    Some((
        i32::try_from(y).ok()?,
        u8::try_from(m).ok()?,
        u8::try_from(d).ok()?,
        of_day,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The literals of durations and times, which [`duration`] reads back.
    /// Dataverse answers 5,000 for a table of more rows: its rows are counted, not asked for.
    #[test]
    fn a_capped_count_is_not_taken() {
        for (url, counts) in [
            ("https://org.crm4.dynamics.com/api/data/v9.2/accounts", false),
            ("https://ORG.crm.dynamics.com:443/api/data/v9.2/accounts", false),
            ("https://org.crm.dynamics.cn/api/data/v9.2/accounts", false),
            (
                "https://org.crm.microsoftdynamics.us/api/data/v9.2/accounts",
                false,
            ),
            (
                "https://org.crm.microsoftdynamics.de/api/data/v9.2/accounts",
                false,
            ),
            ("https://example.com/org.crm.dynamics.com/accounts", true),
        ] {
            assert_eq!(counts_every_row(url), counts, "{url}");
        }
    }

    #[test]
    fn duration_and_time_literals() {
        for ms in [
            0,
            1,
            90_000,
            -5_000,
            86_400_000,
            3 * 86_400_000 + 3_723_004,
            -86_400_001,
        ] {
            let text = iso_duration(ms);
            assert_eq!(duration(&text), Some(ms * 10_000), "{text}");
        }
        assert_eq!(literal(&Literal::Duration(5_400_000), false), "duration'PT1H30M'");
        assert_eq!(literal(&Literal::Duration(5_400_000), true), "time'PT1H30M'");
        let p = Pred::Compare {
            column: "Opens".into(),
            op: CmpOp::Ge,
            value: Literal::Time(30_600_500),
        };
        assert_eq!(filter(&p), "Opens ge 08:30:00.500");
    }

    #[test]
    fn values() {
        assert_eq!(
            value(&json!("2024-02-29"), RemoteType::Date),
            Some(RemoteValue::Date {
                year: 2024,
                month: 2,
                day: 29
            })
        );
        assert_eq!(
            value(
                &json!("2024-02-29T10:20:30.1234567+02:00"),
                RemoteType::DateTimeZone
            ),
            Some(
                RemoteValue::DateTimeZone {
                    year: 2024,
                    month: 2,
                    day: 29,
                    millis: 37_230_123,
                    offset_minutes: 120
                }
                .finer(4567)
            )
        );
        assert_eq!(
            value(&json!("1999-12-31T23:59:59Z"), RemoteType::DateTimeZone),
            Some(RemoteValue::DateTimeZone {
                year: 1999,
                month: 12,
                day: 31,
                millis: 86_399_000,
                offset_minutes: 0
            })
        );
        assert_eq!(
            value(&json!("/Date(86400000)/"), RemoteType::DateTime),
            Some(RemoteValue::DateTime {
                year: 1970,
                month: 1,
                day: 2,
                millis: 0
            })
        );
        assert_eq!(
            value(&json!("9007199254740993"), RemoteType::Int64),
            Some(RemoteValue::Int(9_007_199_254_740_993))
        );
        assert_eq!(value(&json!(70000), RemoteType::Int16), None);
        assert_eq!(
            value(&json!("12.50"), RemoteType::Decimal),
            Some(RemoteValue::Decimal("12.50".into()))
        );
        assert_eq!(
            value(&json!("INF"), RemoteType::Double),
            Some(RemoteValue::Double(f64::INFINITY))
        );
        assert_eq!(
            value(&json!("AQID_w"), RemoteType::Binary),
            Some(RemoteValue::Binary(vec![1, 2, 3, 255]))
        );
        assert_eq!(
            value(&json!("13:45:00.5"), RemoteType::Time),
            Some(RemoteValue::Time { millis: 49_500_500 })
        );
        assert_eq!(value(&json!(1), RemoteType::Text), None);
        assert_eq!(value(&json!(null), RemoteType::Text), Some(RemoteValue::Null));
        assert_eq!(value(&json!("2024-13-01"), RemoteType::Date), None);
    }

    #[test]
    fn durations() {
        assert_eq!(duration("PT1H30M"), Some(54_000_000_000));
        assert_eq!(duration("P1DT0.5S"), Some(864_005_000_000));
        assert_eq!(duration("-PT2.00190018S"), Some(-20_019_001));
        assert_eq!(duration("P3D"), Some(2_592_000_000_000));
        assert_eq!(duration("PT13H20M"), Some(480_000_000_000));
        for bad in [
            "",
            "P",
            "PT",
            "P1Y",
            "P1M",
            "PT1H1H",
            "1H",
            "PT-1S",
            "PT1.5M",
            "P999999999999D",
        ] {
            assert_eq!(duration(bad), None, "{bad}");
        }
        // more than ticks count
        assert_eq!(duration(&format!("PT{}S", "9".repeat(12))), None);
        assert_eq!(duration("PT99999999999S"), Some(999_999_999_990_000_000));
    }

    #[test]
    fn folded_options() {
        let q = RemoteQuery {
            table: vec!["Products".into()],
            columns: Some(vec!["ID".into(), "Price".into()]),
            filter: vec![
                Pred::Compare {
                    column: "Price".into(),
                    op: CmpOp::Gt,
                    value: Literal::Int(5),
                },
                Pred::And(vec![
                    Pred::NotNull("ID".into()),
                    Pred::Compare {
                        column: "Name".into(),
                        op: CmpOp::Eq,
                        value: Literal::Text("O'Hara".into()),
                    },
                ]),
            ],
            sort: vec![
                SortKey {
                    column: "Price".into(),
                    descending: true,
                },
                SortKey {
                    column: "ID".into(),
                    descending: false,
                },
            ],
            limit: Some(10),
            ..RemoteQuery::default()
        };
        // a v2/v3 service has no date literal: a date compares as a datetime at midnight
        let date = Pred::Compare {
            column: "Released".into(),
            op: CmpOp::Ge,
            value: Literal::Date {
                year: 2024,
                month: 3,
                day: 1,
            },
        };
        assert_eq!(filter_for(&date, false), "Released ge 2024-03-01");
        let any = Pred::In {
            column: "Name".into(),
            values: vec![Literal::Text("O'Hara".into()), Literal::Int(2)],
        };
        assert_eq!(filter_for(&any, false), "(Name eq 'O''Hara' or Name eq 2)");
        assert_eq!(
            filter_for(&date, true),
            "Released ge datetime'2024-03-01T00:00:00'"
        );
        // a datetimezone is a dateTimeOffset, its offset kept (v2/v3: `datetimeoffset'…'`);
        // a datetime exists only in v2/v3
        let at = |millis, offset_minutes| Pred::Compare {
            column: "Modified".into(),
            op: CmpOp::Ge,
            value: Literal::DateTime {
                year: 2025,
                month: 1,
                day: 3,
                millis,
                offset_minutes,
            },
        };
        assert_eq!(
            filter_for(&at(30_600_500, Some(0)), false),
            "Modified ge 2025-01-03T08:30:00.500Z"
        );
        assert_eq!(
            filter_for(&at(0, Some(-330)), false),
            "Modified ge 2025-01-03T00:00:00-05:30"
        );
        assert_eq!(
            filter_for(&at(45_296_000, Some(60)), true),
            "Modified ge datetimeoffset'2025-01-03T12:34:56+01:00'"
        );
        assert_eq!(
            filter_for(&at(45_296_007, None), true),
            "Modified ge datetime'2025-01-03T12:34:56.007'"
        );
        assert!(compares_local_datetime(&Pred::And(vec![at(0, None)])));
        assert!(!compares_local_datetime(&at(0, Some(0))));
        let o = system_options(&q);
        assert_eq!(
            o,
            [
                ("$select".to_string(), "ID,Price".to_string()),
                (
                    "$filter".to_string(),
                    "(Price gt 5) and ((ID ne null) and (Name eq 'O''Hara'))".to_string()
                ),
                ("$orderby".to_string(), "Price desc,ID".to_string()),
                ("$top".to_string(), "10".to_string()),
            ]
        );
    }

    /// An error the service gives in place of an entity, with a status of success, is not an entity of nulls.
    #[test]
    fn an_error_in_place_of_an_entity_is_an_error() {
        let e = entity(br#"{"error":{"code":"x","message":"no manager today"}}"#, "u").unwrap_err();
        assert!(e.message.contains("no manager today"), "{}", e.message);
        assert!(entity(br#"{"Name":"Ada","error":"none"}"#, "u").is_ok());
    }
}
