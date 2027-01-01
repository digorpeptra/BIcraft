//! Three of Power Query's Microsoft business-application connectors, all OData v4 services read
//! through [`crate::odata::Feed`]. The first two sign in with a Microsoft Entra ID organizational
//! account only (the bearer token `source.sign_in` gives the URL; any other credential is refused
//! before a request is sent):
//!
//! - `Cds.Entities(url [, options])`, Common Data Service (legacy): a Dataverse environment's Web
//!   API (`<url>/api/data/v9.2/`). The navigation table has one group, `entities`
//!   (`Source{[Group="entities"]}[Data]`), whose rows are the entity sets
//!   (`{[EntitySetName="accounts"]}[Data]`). `ReorderColumns` (default true) gives the columns in
//!   name order; `UseFormattedValue` (default true) adds a `<field>_display` text column for each
//!   choice (picklist, state and status) field, read from the field's
//!   `OData.Community.Display.V1.FormattedValue` annotation; the fields come from the table's
//!   attribute definitions (`EntityDefinitions`).
//! - `Dynamics365BusinessCentral.ApiContentsWithOptions(environment, company, apiRoute
//!   [, options])`, Business Central online's API
//!   (`https://api.businesscentral.dynamics.com/v2.0/<environment>/api/<route>/`): the companies
//!   (`companies`), the API routes (`v2.0`, or a custom `publisher/group/version` given as
//!   `apiRoute`), then the route's entity sets, each read at `companies(<id>)/<set>`. The
//!   navigation starts at the first argument not given; an environment must be given (listing the
//!   environments needs Business Central's administration service, which bicraft does not call).
//! - `DynamicsNav.Contents(url, company)` (Dynamics NAV) and
//!   `Dynamics365BusinessCentralOnPremises.Contents(url, company)` (Business Central on
//!   premises), the same service: the OData V4 web services a server instance publishes
//!   (`https://<server>:<port>/<instance>/ODataV4/`), each read at
//!   `Company('<name>')/<service>`, with a Basic credential only (a user name and a password or
//!   web service access key). A company must be given.
//!
//! Pages follow `@odata.nextLink` with `Prefer: odata.maxpagesize` (Dataverse: 5000), and the
//! row and page caps of [`crate::Settings`]. See docs/formats/dynamics.md.
//! Role: connect connector

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, NavEntry, Pred, RemoteColumn, RemoteQuery, RemoteRows, Source,
};
use serde_json::Value;

use crate::auth::Credential;
use crate::http::{self, Client, net, source, unsupported};
use crate::odata::{self, Annotated, Feed};
use crate::odata_nav;

/// `Cds.Entities`.
pub const CDS: &str = "Cds.Entities";
/// `Dynamics365BusinessCentral.ApiContentsWithOptions`.
pub const BUSINESS_CENTRAL: &str = "Dynamics365BusinessCentral.ApiContentsWithOptions";
/// `DynamicsNav.Contents`.
pub const NAV: &str = "DynamicsNav.Contents";
/// `Dynamics365BusinessCentralOnPremises.Contents`: the same OData V4 service as [`NAV`], under
/// Business Central on premises' own connector (Learn: Basic only, `url` and a nullable
/// `company`).
pub const BC_ON_PREMISES: &str = "Dynamics365BusinessCentralOnPremises.Contents";
/// The entity set of a NAV or Business Central server's companies, not a web service.
const NAV_COMPANY_SET: &str = "Company";
/// Business Central online's API root, before the environment.
pub const BUSINESS_CENTRAL_ROOT: &str = "https://api.businesscentral.dynamics.com/v2.0/";
/// The Dataverse Web API version read, below an environment's URL.
pub const WEB_API: &str = "api/data/v9.2/";
/// Business Central's standard API route.
pub const STANDARD_ROUTE: &str = "v2.0";
/// The annotation of a choice field's label.
pub const FORMATTED_VALUE: &str = "OData.Community.Display.V1.FormattedValue";
/// Dataverse's page size (Learn: the Web API returns at most 5000 rows a page).
const DATAVERSE_PAGE: u32 = 5000;
/// Largest `ODataMaxPageSize`.
const MAX_PAGE_SIZE: f64 = 1_000_000.0;
/// Most companies or attributes read from one answer.
const MAX_LIST: usize = 100_000;

/// The functions this module runs.
pub fn handles(function: &str) -> bool {
    matches!(function, CDS | BUSINESS_CENTRAL | NAV | BC_ON_PREMISES)
}

/// Refuses `url` unless the credential it is sent with is a Microsoft Entra sign-in.
pub(crate) fn require_entra(
    client: &Client,
    url: &str,
    function: &str,
    signin_url: &str,
) -> Result<(), ConnectError> {
    match client.credential(url) {
        Credential::Bearer { .. } | Credential::Unavailable { .. } => Ok(()),
        other => Err(ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{function} signs in with a Microsoft Entra ID organizational account only (credential \
                 found: {}); sign in with source.sign_in {{kind: odata, url: \"{signin_url}\"}}",
                other.kind()
            ),
        )),
    }
}

fn logical(v: &Arg, function: &str, name: &str) -> Result<Option<bool>, ConnectError> {
    match v {
        Arg::Null => Ok(None),
        Arg::Logical(b) => Ok(Some(*b)),
        _ => Err(unsupported(format!(
            "{function}: `{name}` must be true, false or null"
        ))),
    }
}

fn text(v: Option<&Arg>, function: &str, name: &str) -> Result<Option<String>, ConnectError> {
    match v {
        None | Some(Arg::Null) => Ok(None),
        Some(Arg::Text(t)) if !t.trim().is_empty() => Ok(Some(t.trim().to_string())),
        Some(_) => Err(unsupported(format!("{function}: `{name}` must be text or null"))),
    }
}

fn header(name: &str, value: String) -> (String, String) {
    (name.to_string(), value)
}

/// The OData options of a service read by this module.
fn feed_options(url: String, headers: Vec<(String, String)>, timeout: Option<Duration>) -> odata::Options {
    odata::Options {
        url,
        headers,
        query: Vec::new(),
        timeout,
        more_columns: false,
        function_overloads: None,
        omit_nulls: false,
    }
}

// ---------------------------------------------------------------------------------------------
// Cds.Entities

/// The checked arguments of a `Cds.Entities` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdsOptions {
    /// The environment's URL, ending with `/`.
    pub url: String,
    pub reorder: bool,
    pub formatted: bool,
}

/// Checks a `Cds.Entities` call's arguments.
pub fn cds_options(args: &[Arg]) -> Result<CdsOptions, ConnectError> {
    if args.len() > 2 {
        return Err(unsupported(format!("{CDS} takes a URL and an options record")));
    }
    let Some(url) = text(args.first(), CDS, "url")? else {
        return Err(unsupported(format!(
            "{CDS}: give the environment's URL (https://<org>.crm.dynamics.com/)"
        )));
    };
    http::check_url(&url)?;
    let rest = url.split_once("://").map_or("", |(_, r)| r);
    let path = rest.find('/').and_then(|i| rest.get(i..)).unwrap_or("");
    if !path.trim_end_matches('/').is_empty() {
        return Err(unsupported(format!(
            "{CDS}: give the environment's URL without a path (https://<org>.crm.dynamics.com/); the \
             Web API's path is added"
        )));
    }
    let mut out = CdsOptions {
        url: format!("{}/", url.trim_end_matches('/')),
        reorder: true,
        formatted: true,
    };
    match args.get(1) {
        None | Some(Arg::Null) => {}
        Some(Arg::Record(fields)) => {
            for (name, v) in fields {
                match name.as_str() {
                    "ReorderColumns" => out.reorder = logical(v, CDS, name)?.unwrap_or(true),
                    "UseFormattedValue" => out.formatted = logical(v, CDS, name)?.unwrap_or(true),
                    other => {
                        return Err(unsupported(format!(
                            "{CDS}: the option `{other}` is not supported by bicraft (it takes \
                             ReorderColumns and UseFormattedValue)"
                        )));
                    }
                }
            }
        }
        Some(_) => return Err(unsupported(format!("{CDS}: the options must be a record"))),
    }
    Ok(out)
}

/// One `Cds.Entities` call: the group `entities`, then the Web API's entity sets.
pub struct Cds {
    client: Arc<Client>,
    opts: CdsOptions,
    feed: Option<Feed>,
}

/// The navigation group of the entity sets.
pub const ENTITIES: &str = "entities";

impl Cds {
    pub fn new(client: Arc<Client>, opts: CdsOptions) -> Self {
        Self {
            client,
            opts,
            feed: None,
        }
    }

    fn api(&self) -> String {
        format!("{}{WEB_API}", self.opts.url)
    }

    fn headers(&self) -> Vec<(String, String)> {
        let mut prefer = format!("odata.maxpagesize={DATAVERSE_PAGE}");
        if self.opts.formatted {
            prefer.push_str(&format!(",odata.include-annotations=\"{FORMATTED_VALUE}\""));
        }
        vec![header("Prefer", prefer)]
    }

    fn feed(&mut self) -> Result<&mut Feed, ConnectError> {
        if self.feed.is_none() {
            let api = self.api();
            require_entra(&self.client, &api, CDS, &self.opts.url)?;
            let mut f = Feed::open(Arc::clone(&self.client), feed_options(api, self.headers(), None))?;
            if self.opts.reorder {
                f.sort_columns();
            }
            self.feed = Some(f);
        }
        self.feed
            .as_mut()
            .ok_or_else(|| net(format!("{CDS}: the Web API could not be read")))
    }

    /// The entity set a table path names (`entities`, set).
    fn set_of(path: &[String]) -> Result<&str, ConnectError> {
        match path {
            [g, set] if g == ENTITIES => Ok(set),
            _ => Err(source(format!("{CDS}: nothing at {}", path.join(" › ")))),
        }
    }

    /// Adds the `_display` columns of `set`'s choice fields, read once from its attribute
    /// definitions.
    fn prepare(&mut self, set: &str) -> Result<(), ConnectError> {
        let formatted = self.opts.formatted;
        let api = self.api();
        let headers = self.headers();
        let client = Arc::clone(&self.client);
        let feed = self.feed()?;
        if !formatted || feed.is_annotated(set) {
            return Ok(());
        }
        let pairs = vec![
            (
                "$filter".to_string(),
                format!("EntitySetName eq '{}'", set.replace('\'', "''")),
            ),
            ("$select".to_string(), "LogicalName".to_string()),
            (
                "$expand".to_string(),
                "Attributes($select=LogicalName,AttributeType)".to_string(),
            ),
        ];
        let url = http::with_query(&http::join_path(&api, "EntityDefinitions"), &pairs);
        let doc = odata::get_json(&client, &feed_options(api, headers, None), &url)?;
        feed.annotate(set, choice_fields(&doc));
        Ok(())
    }
}

/// The `_display` columns of the choice fields an `EntityDefinitions` answer lists.
pub fn choice_fields(doc: &Value) -> Vec<Annotated> {
    let attrs = doc
        .get("value")
        .and_then(Value::as_array)
        .and_then(|v| v.first())
        .and_then(|e| e.get("Attributes"))
        .and_then(Value::as_array);
    let Some(attrs) = attrs else {
        return Vec::new();
    };
    attrs
        .iter()
        .take(MAX_LIST)
        .filter(|a| {
            matches!(
                a.get("AttributeType").and_then(Value::as_str),
                Some("Picklist" | "State" | "Status")
            )
        })
        .filter_map(|a| a.get("LogicalName").and_then(Value::as_str))
        .map(|name| Annotated {
            column: format!("{name}_display"),
            property: name.to_string(),
            annotation: FORMATTED_VALUE.to_string(),
        })
        .collect()
}

/// `path` with its group removed, for the feed.
fn in_feed(q: &RemoteQuery, set: &str) -> RemoteQuery {
    RemoteQuery {
        table: vec![set.to_string()],
        ..q.clone()
    }
}

impl Source for Cds {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        match path {
            [] => Ok(vec![NavEntry {
                name: ENTITIES.into(),
                kind: "Folder".into(),
                leaf: false,
                fields: vec![("Group".into(), ENTITIES.into())],
            }]),
            [g] if g == ENTITIES => Ok(self
                .feed()?
                .set_names()
                .into_iter()
                .map(|n| NavEntry {
                    fields: vec![("EntitySetName".into(), n.clone())],
                    name: n,
                    kind: "Table".into(),
                    leaf: true,
                })
                .collect()),
            _ => Err(source(format!("{CDS}: nothing to list at {}", path.join(" › ")))),
        }
    }

    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        if path.is_empty() {
            &["Group"]
        } else {
            &["EntitySetName"]
        }
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let set = Self::set_of(path)?.to_string();
        self.prepare(&set)?;
        self.feed()?.columns(&[set])
    }

    fn structured(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let set = Self::set_of(path)?.to_string();
        self.prepare(&set)?;
        self.feed()?.structured(&[set])
    }

    fn folds_sort(&self) -> bool {
        true
    }

    fn folds_filter(&self, pred: &Pred) -> bool {
        self.feed.as_ref().is_none_or(|f| f.folds_filter(pred))
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let set = Self::set_of(&q.table)?.to_string();
        self.prepare(&set)?;
        self.feed()?.native(&in_feed(q, &set))
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let set = Self::set_of(&q.table)?.to_string();
        self.prepare(&set)?;
        self.feed()?.fetch(&in_feed(q, &set), max_rows)
    }
}

// ---------------------------------------------------------------------------------------------
// Dynamics365BusinessCentral.ApiContentsWithOptions

/// The checked arguments of an `ApiContentsWithOptions` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BcOptions {
    pub environment: String,
    pub company: Option<String>,
    pub route: Option<String>,
    pub headers: Vec<(String, String)>,
    pub timeout: Option<Duration>,
}

/// An environment name: letters, digits, `-` and `_`, at most 64 characters.
fn environment_ok(e: &str) -> bool {
    !e.is_empty()
        && e.len() <= 64
        && e.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// An API route: `v2.0`, or `publisher/group/version`, each part letters, digits, `.`, `-`, `_`.
fn route_ok(r: &str) -> bool {
    let parts: Vec<&str> = r.split('/').collect();
    matches!(parts.len(), 1 | 3)
        && parts.iter().all(|p| {
            !p.is_empty()
                && *p != "."
                && *p != ".."
                && p.len() <= 64
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        })
}

/// Checks an `ApiContentsWithOptions` call's arguments.
pub fn bc_options(args: &[Arg]) -> Result<BcOptions, ConnectError> {
    let f = BUSINESS_CENTRAL;
    if args.len() > 4 {
        return Err(unsupported(format!(
            "{f} takes an environment, a company, an API route and an options record"
        )));
    }
    let Some(environment) = text(args.first(), f, "environment")? else {
        return Err(unsupported(format!(
            "{f}: give the environment (Production, a sandbox's name…); listing the environments \
             you can reach needs Business Central's administration service, which bicraft does not call"
        )));
    };
    if !environment_ok(&environment) {
        return Err(unsupported(format!(
            "{f}: `{}` is not an environment name (letters, digits, - and _)",
            http::clip(&environment)
        )));
    }
    let company = text(args.get(1), f, "company")?;
    let route = text(args.get(2), f, "apiRoute")?.map(|r| r.trim_matches('/').to_string());
    if let Some(r) = &route
        && !route_ok(r)
    {
        return Err(unsupported(format!(
            "{f}: `{}` is not an API route (v2.0, or publisher/group/version)",
            http::clip(r)
        )));
    }
    let mut headers = Vec::new();
    let mut timeout = None;
    match args.get(3) {
        None | Some(Arg::Null) => {}
        Some(Arg::Record(fields)) => {
            for (name, v) in fields {
                match (name.as_str(), v) {
                    (_, Arg::Null) => {}
                    // Learn documents no request header for it, and Business Central online
                    // already reads almost every OData GET with read-only intent: checked only
                    ("UseReadOnlyReplica", v) => {
                        logical(v, f, name)?;
                    }
                    ("AcceptLanguage", Arg::Text(t)) => {
                        headers.push(header("Accept-Language", t.trim().into()))
                    }
                    ("Timeout", Arg::Duration(ms)) if *ms > 0 => {
                        timeout = Some(Duration::from_millis(ms.unsigned_abs()));
                    }
                    ("ODataMaxPageSize", Arg::Number(n))
                        if n.is_finite() && n.fract() == 0.0 && *n >= 1.0 && *n <= MAX_PAGE_SIZE =>
                    {
                        headers.push(header("Prefer", format!("odata.maxpagesize={n}")));
                    }
                    ("AcceptLanguage" | "Timeout" | "ODataMaxPageSize", _) => {
                        return Err(unsupported(format!(
                            "{f}: `{name}` must be {}",
                            match name.as_str() {
                                "AcceptLanguage" => "text",
                                "Timeout" => "a positive duration",
                                _ => "a whole number from 1 to 1000000",
                            }
                        )));
                    }
                    (other, _) => {
                        return Err(unsupported(format!(
                            "{f}: the option `{other}` is not supported by bicraft (it takes \
                             UseReadOnlyReplica, AcceptLanguage, Timeout and ODataMaxPageSize)"
                        )));
                    }
                }
            }
        }
        Some(_) => return Err(unsupported(format!("{f}: the options must be a record"))),
    }
    http::check_headers(&headers)?;
    Ok(BcOptions {
        environment,
        company,
        route,
        headers,
        timeout,
    })
}

/// A company: its name and id.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Company {
    name: String,
    id: String,
}

/// A company id as Business Central gives it: a GUID (hex digits and `-`).
fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// One `ApiContentsWithOptions` call.
pub struct BusinessCentral {
    client: Arc<Client>,
    /// The API root before the environment, ending with `/`.
    root: String,
    opts: BcOptions,
    companies: Option<Vec<Company>>,
    /// The entity sets of a company's API route, by (company id, route).
    feeds: HashMap<(String, String), Feed>,
}

/// Where a navigation path lands.
enum At {
    Companies,
    Routes,
    Sets {
        company: String,
        route: String,
    },
    Table {
        company: String,
        route: String,
        set: String,
    },
}

impl BusinessCentral {
    /// `root`: the API's root before the environment ([`BUSINESS_CENTRAL_ROOT`]).
    pub fn new(client: Arc<Client>, root: &str, opts: BcOptions) -> Self {
        Self {
            client,
            root: format!("{}/", root.trim_end_matches('/')),
            opts,
            companies: None,
            feeds: HashMap::new(),
        }
    }

    /// The URL of an API route of the environment, ending with `/`.
    fn api(&self, route: &str) -> String {
        format!("{}{}/api/{route}/", self.root, self.opts.environment)
    }

    fn at(&self, path: &[String]) -> Result<At, ConnectError> {
        let mut rest = path.iter();
        let company = match &self.opts.company {
            Some(c) => c.clone(),
            None => match rest.next() {
                Some(c) => c.clone(),
                None => return Ok(At::Companies),
            },
        };
        let route = match &self.opts.route {
            Some(r) => r.clone(),
            None => match rest.next() {
                Some(r) => r.clone(),
                None => return Ok(At::Routes),
            },
        };
        let Some(set) = rest.next() else {
            return Ok(At::Sets { company, route });
        };
        if rest.next().is_some() {
            return Err(source(format!(
                "{BUSINESS_CENTRAL}: nothing at {}",
                path.join(" › ")
            )));
        }
        Ok(At::Table {
            company,
            route,
            set: set.clone(),
        })
    }

    fn companies(&mut self) -> Result<&[Company], ConnectError> {
        if self.companies.is_none() {
            let api = self.api(STANDARD_ROUTE);
            require_entra(
                &self.client,
                &api,
                BUSINESS_CENTRAL,
                "https://api.businesscentral.dynamics.com/",
            )?;
            let opts = feed_options(api.clone(), self.opts.headers.clone(), self.opts.timeout);
            let mut out = Vec::new();
            let mut at = http::join_path(&api, "companies");
            let mut seen = HashSet::from([at.clone()]);
            loop {
                let doc = odata::get_json(&self.client, &opts, &at)?;
                odata::stopped(&doc, &at)?;
                let list = doc
                    .get("value")
                    .and_then(Value::as_array)
                    .ok_or_else(|| net(format!("{BUSINESS_CENTRAL}: the companies answer holds no list")))?;
                for c in list {
                    let (Some(name), Some(id)) = (
                        c.get("name").and_then(Value::as_str),
                        c.get("id").and_then(Value::as_str),
                    ) else {
                        continue;
                    };
                    if !id_ok(id) {
                        return Err(net(format!(
                            "{BUSINESS_CENTRAL}: the company `{}` has the id `{}`, not a GUID",
                            http::clip(name),
                            http::clip(id)
                        )));
                    }
                    out.push(Company {
                        name: name.to_string(),
                        id: id.to_string(),
                    });
                }
                let next = odata_nav::next_page(odata::next_link(&doc), &at, &api, "the companies")?;
                let Some(next) = next.filter(|_| out.len() < MAX_LIST) else {
                    break;
                };
                if !seen.insert(next.clone()) {
                    return Err(net(format!(
                        "{BUSINESS_CENTRAL}: the list of companies does not end"
                    )));
                }
                at = next;
            }
            out.truncate(MAX_LIST);
            self.companies = Some(out);
        }
        Ok(self.companies.as_deref().unwrap_or_default())
    }

    fn feed(&mut self, company: &str, route: &str) -> Result<&mut Feed, ConnectError> {
        let id = self
            .companies()?
            .iter()
            .find(|c| c.name == company)
            .map(|c| c.id.clone())
            .ok_or_else(|| {
                source(format!(
                    "{BUSINESS_CENTRAL}: the environment `{}` has no company `{}`",
                    self.opts.environment,
                    http::clip(company)
                ))
            })?;
        if !route_ok(route) {
            return Err(source(format!(
                "{BUSINESS_CENTRAL}: `{}` is not an API route",
                http::clip(route)
            )));
        }
        let key = (id.clone(), route.to_string());
        if !self.feeds.contains_key(&key) {
            let api = self.api(route);
            let mut f = Feed::open(
                Arc::clone(&self.client),
                feed_options(api, self.opts.headers.clone(), self.opts.timeout),
            )?;
            f.rebase_sets(&format!("companies({id})"));
            self.feeds.insert(key.clone(), f);
        }
        self.feeds
            .get_mut(&key)
            .ok_or_else(|| net(format!("{BUSINESS_CENTRAL}: the API could not be read")))
    }

    fn table(&mut self, path: &[String]) -> Result<(&mut Feed, String), ConnectError> {
        match self.at(path)? {
            At::Table { company, route, set } if set != "companies" => {
                Ok((self.feed(&company, &route)?, set))
            }
            _ => Err(source(format!(
                "{BUSINESS_CENTRAL}: {} is not a table",
                path.join(" › ")
            ))),
        }
    }
}

impl Source for BusinessCentral {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        let folder = |name: String, kind: &str| NavEntry {
            name,
            kind: kind.into(),
            leaf: false,
            fields: Vec::new(),
        };
        match self.at(path)? {
            At::Companies => Ok(self
                .companies()?
                .iter()
                .map(|c| folder(c.name.clone(), "Company"))
                .collect()),
            At::Routes => Ok(vec![folder(STANDARD_ROUTE.into(), "Folder")]),
            At::Sets { company, route } => Ok(self
                .feed(&company, &route)?
                .set_names()
                .into_iter()
                .filter(|n| n != "companies")
                .map(|n| NavEntry {
                    name: n,
                    kind: "Table".into(),
                    leaf: true,
                    fields: vec![("Signature".into(), "table".into())],
                })
                .collect()),
            At::Table { .. } => Err(source(format!(
                "{BUSINESS_CENTRAL}: nothing to list at {}",
                path.join(" › ")
            ))),
        }
    }

    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        if matches!(self.at(path), Ok(At::Sets { .. })) {
            &["Signature"]
        } else {
            &[]
        }
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let (feed, set) = self.table(path)?;
        feed.columns(&[set])
    }

    fn structured(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let (feed, set) = self.table(path)?;
        feed.structured(&[set])
    }

    fn folds_sort(&self) -> bool {
        true
    }

    fn folds_filter(&self, pred: &Pred) -> bool {
        self.feeds.values().all(|f| f.folds_filter(pred))
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let (feed, set) = self.table(&q.table)?;
        let q = in_feed(q, &set);
        feed.native(&q)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let (feed, set) = self.table(&q.table)?;
        let q = in_feed(q, &set);
        feed.fetch(&q, max_rows)
    }
}

// ---------------------------------------------------------------------------------------------
// DynamicsNav.Contents and Dynamics365BusinessCentralOnPremises.Contents

/// The checked arguments of a `DynamicsNav.Contents` or
/// `Dynamics365BusinessCentralOnPremises.Contents` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavOptions {
    /// The function called ([`NAV`] or [`BC_ON_PREMISES`]), which messages name.
    pub function: &'static str,
    /// The OData V4 URL of the server instance, ending with `/`.
    pub url: String,
    pub company: String,
}

/// Checks a `DynamicsNav.Contents` call's arguments.
pub fn nav_options(args: &[Arg]) -> Result<NavOptions, ConnectError> {
    nav_options_for(NAV, args)
}

/// Checks the arguments of `function` ([`NAV`] or [`BC_ON_PREMISES`]): the OData URL, then the
/// company.
pub fn nav_options_for(function: &'static str, args: &[Arg]) -> Result<NavOptions, ConnectError> {
    if args.len() > 2 {
        return Err(unsupported(format!(
            "{function} takes an OData URL and a company"
        )));
    }
    let Some(url) = text(args.first(), function, "url")? else {
        return Err(unsupported(format!(
            "{function}: give the server instance's OData URL (https://<server>:<port>/<instance>/ODataV4/)"
        )));
    };
    http::check_url(&url)?;
    if url.contains(['?', '#']) {
        return Err(unsupported(format!(
            "{function}: give the server instance's OData URL without a query (https://<server>:<port>/<instance>/ODataV4/)"
        )));
    }
    let Some(company) = text(args.get(1), function, "company")? else {
        return Err(unsupported(format!(
            "{function}: give the company; bicraft does not list a server's companies (Learn does not \
             document what the connector lists without one)"
        )));
    };
    Ok(NavOptions {
        function,
        url: format!("{}/", url.trim_end_matches('/')),
        company,
    })
}

/// The path segment of a company: `Company('<name>')`, the name's quotes doubled and the name
/// percent-encoded (a `/` too, so the segment stays one).
pub fn company_segment(name: &str) -> String {
    format!(
        "{NAV_COMPANY_SET}('{}')",
        http::encode(&name.replace('\'', "''")).replace('/', "%2F")
    )
}

/// One `DynamicsNav.Contents` or `Dynamics365BusinessCentralOnPremises.Contents` call: the
/// company's web services.
pub struct Nav {
    client: Arc<Client>,
    opts: NavOptions,
    feed: Option<Feed>,
}

impl Nav {
    pub fn new(client: Arc<Client>, opts: NavOptions) -> Self {
        Self {
            client,
            opts,
            feed: None,
        }
    }

    fn feed(&mut self) -> Result<&mut Feed, ConnectError> {
        if self.feed.is_none() {
            let url = self.opts.url.clone();
            let function = self.opts.function;
            match self.client.credential(&url) {
                Credential::Basic { .. } => {}
                other => {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Credentials,
                        format!(
                            "{function} signs in with Basic only (a user name and a password or web \
                             service access key; Windows sign-in is not sent; credential found: {}); \
                             store one with source.credentials {{kind: web, url: \"{}\", \
                             authentication: basic, user, password}}",
                            other.kind(),
                            http::clip(&url)
                        ),
                    ));
                }
            }
            let mut f = Feed::open(Arc::clone(&self.client), feed_options(url, Vec::new(), None))?;
            f.rebase_sets(&company_segment(&self.opts.company));
            self.feed = Some(f);
        }
        self.feed.as_mut().ok_or_else(|| {
            net(format!(
                "{}: the OData web services could not be read",
                self.opts.function
            ))
        })
    }

    /// The web service a table path names.
    fn service_of<'p>(&self, path: &'p [String]) -> Result<&'p str, ConnectError> {
        match path {
            [s] if s != NAV_COMPANY_SET => Ok(s),
            _ => Err(source(format!(
                "{}: {} is not a web service",
                self.opts.function,
                path.join(" › ")
            ))),
        }
    }
}

impl Source for Nav {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if !path.is_empty() {
            return Err(source(format!(
                "{}: nothing to list at {}",
                self.opts.function,
                path.join(" › ")
            )));
        }
        Ok(self
            .feed()?
            .set_names()
            .into_iter()
            .filter(|n| n != NAV_COMPANY_SET)
            .map(|n| NavEntry {
                name: n,
                kind: "Table".into(),
                leaf: true,
                fields: vec![("Signature".into(), "table".into())],
            })
            .collect())
    }

    fn fields(&self, _: &[String]) -> &'static [&'static str] {
        &["Signature"]
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let set = self.service_of(path)?.to_string();
        self.feed()?.columns(&[set])
    }

    fn structured(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let set = self.service_of(path)?.to_string();
        self.feed()?.structured(&[set])
    }

    fn folds_sort(&self) -> bool {
        true
    }

    fn folds_filter(&self, pred: &Pred) -> bool {
        self.feed.as_ref().is_none_or(|f| f.folds_filter(pred))
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let set = self.service_of(&q.table)?.to_string();
        self.feed()?.native(&in_feed(q, &set))
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let set = self.service_of(&q.table)?.to_string();
        self.feed()?.fetch(&in_feed(q, &set), max_rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments() {
        let t = |s: &str| Arg::Text(s.into());
        let o = cds_options(&[t("https://org.crm.dynamics.com")]).unwrap();
        assert_eq!(o.url, "https://org.crm.dynamics.com/");
        assert!(o.reorder && o.formatted);
        let o = cds_options(&[
            t("https://org.crm.dynamics.com/"),
            Arg::Record(vec![
                ("ReorderColumns".into(), Arg::Null),
                ("UseFormattedValue".into(), Arg::Logical(false)),
            ]),
        ])
        .unwrap();
        assert!(o.reorder && !o.formatted);
        for bad in [
            vec![],
            vec![t("org.crm.dynamics.com")],
            vec![t("https://org.crm.dynamics.com/api/data/v9.2")],
            vec![
                t("https://org.crm.dynamics.com/"),
                Arg::Record(vec![("Query".into(), Arg::Null)]),
            ],
            vec![t("https://org.crm.dynamics.com/"), Arg::Text("x".into())],
        ] {
            assert!(cds_options(&bad).is_err(), "{bad:?}");
        }
        let o = bc_options(&[t("Production"), Arg::Null, t("/v2.0/")]).unwrap();
        assert_eq!(o.route.as_deref(), Some("v2.0"));
        let o = bc_options(&[
            t("Sandbox-1"),
            t("CRONUS"),
            Arg::Null,
            Arg::Record(vec![
                ("UseReadOnlyReplica".into(), Arg::Logical(true)),
                ("ODataMaxPageSize".into(), Arg::Number(100.0)),
            ]),
        ])
        .unwrap();
        assert_eq!(o.headers, [header("Prefer", "odata.maxpagesize=100".into())]);
        for bad in [
            vec![],
            vec![Arg::Null],
            vec![t("Prod/../x")],
            vec![t("Production"), Arg::Null, t("a/b")],
            vec![t("Production"), Arg::Null, t("../x/y")],
            vec![
                t("Production"),
                Arg::Null,
                Arg::Null,
                Arg::Record(vec![("ODataMaxPageSize".into(), Arg::Number(0.5))]),
            ],
            vec![
                t("Production"),
                Arg::Null,
                Arg::Null,
                Arg::Record(vec![("Tenant".into(), t("x"))]),
            ],
            vec![
                t("Production"),
                Arg::Null,
                Arg::Null,
                Arg::Record(vec![("UseReadOnlyReplica".into(), t("yes"))]),
            ],
        ] {
            assert!(bc_options(&bad).is_err(), "{bad:?}");
        }
        let o = nav_options(&[t("https://nav:7048/BC/ODataV4"), t(" CRONUS ")]).unwrap();
        assert_eq!(o.url, "https://nav:7048/BC/ODataV4/");
        assert_eq!(o.company, "CRONUS");
        for bad in [
            vec![],
            vec![t("https://nav:7048/BC/ODataV4/")],
            vec![t("https://nav:7048/BC/ODataV4/"), Arg::Null],
            vec![t("nav:7048/BC/ODataV4/"), t("CRONUS")],
            vec![t("https://nav:7048/BC/ODataV4/?x=1"), t("CRONUS")],
            vec![t("https://nav:7048/BC/ODataV4/"), Arg::Number(1.0)],
            vec![t("https://nav:7048/BC/ODataV4/"), t("CRONUS"), Arg::Null],
        ] {
            assert!(nav_options(&bad).is_err(), "{bad:?}");
        }
        // one path segment, whatever the name holds
        assert_eq!(
            company_segment("O'Neil / Sons Ltd."),
            "Company('O''Neil%20%2F%20Sons%20Ltd.')"
        );
    }

    /// Hostile arguments and attribute answers: an error or a value, never a panic.
    #[test]
    fn hostile_arguments_and_answers() {
        let huge = "x".repeat(1 << 20);
        let mut deep = Arg::Null;
        for _ in 0..200 {
            deep = Arg::Record(vec![("UseReadOnlyReplica".into(), deep)]);
        }
        let values = vec![
            Arg::Null,
            Arg::Logical(true),
            Arg::Number(f64::NAN),
            Arg::Number(f64::INFINITY),
            Arg::Number(-1e308),
            Arg::Duration(i64::MIN),
            Arg::Duration(i64::MAX),
            Arg::Text(String::new()),
            Arg::Text(huge.clone()),
            Arg::Text("https://h/\u{0}".into()),
            Arg::Text("\u{202e}..//..".into()),
            Arg::Binary(vec![0; 16]),
            Arg::List(vec![Arg::Null; 1000]),
            Arg::Other("function"),
            deep,
        ];
        let options = |v: &Arg| {
            [
                "ReorderColumns",
                "UseFormattedValue",
                "UseReadOnlyReplica",
                "AcceptLanguage",
                "Timeout",
                "ODataMaxPageSize",
                huge.as_str(),
            ]
            .map(|n| Arg::Record(vec![(n.to_string(), v.clone())]))
        };
        for v in &values {
            for i in 0..5 {
                let mut a = [
                    Arg::Text("https://org.crm.dynamics.com/".into()),
                    Arg::Null,
                    Arg::Null,
                    Arg::Null,
                    Arg::Null,
                ];
                if let Some(x) = a.get_mut(i) {
                    *x = v.clone();
                }
                let _ = cds_options(&a[..i.max(1) + 1]);
                let _ = bc_options(&a[..i.max(1) + 1]);
                let _ = nav_options(&a[..i.max(1) + 1]);
            }
            for o in options(v) {
                let _ = cds_options(&[Arg::Text("https://org.crm.dynamics.com/".into()), o.clone()]);
                let _ = bc_options(&[Arg::Text("Production".into()), Arg::Null, Arg::Null, o]);
            }
        }
        for doc in [
            serde_json::json!(null),
            serde_json::json!({"value": "x"}),
            serde_json::json!({"value": [{"Attributes": [1, null, {"AttributeType": "Picklist"}, {"AttributeType": "Status", "LogicalName": 5}]}]}),
            serde_json::json!({"value": [{"Attributes": {"a": 1}}]}),
        ] {
            assert!(choice_fields(&doc).is_empty(), "{doc}");
        }
    }
}
