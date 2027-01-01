//! Azure Synapse Analytics workspace entry of the SQL Server connector: `Synapse.Contents(option?)`.
//!
//! Microsoft Learn's *Azure Synapse Analytics workspace* connector page names the function, a
//! Microsoft Entra sign-in and a Navigator of "workspaces, databases, and tables", found through
//! Azure role-based access control. BIcraft lists them through Azure Resource Manager's public
//! REST API, each listing paged by `nextLink` and bounded in pages, bytes, entries and time:
//!
//! - subscriptions: `GET {arm}/subscriptions?api-version=2022-12-01` (*Subscriptions - List*);
//! - their workspaces: `GET {arm}/subscriptions/{id}/providers/Microsoft.Synapse/workspaces`
//!   (*Workspaces - List*, api-version 2021-06-01);
//! - a workspace's dedicated SQL pools: `GET {workspace id}/sqlPools` (*Sql Pools - List By
//!   Workspace*), each with its `properties.status`: a pool that is not `Online` is named with its
//!   status and never reached.
//!
//! A workspace lists the serverless pool ([`SERVERLESS`], `<workspace>-ondemand.sql.azuresynapse.net`,
//! its databases as `Sql.Databases` lists them) and its dedicated pools (each one database named
//! after the pool on `<workspace>.sql.azuresynapse.net`); a database's tables are read and folded
//! as `Sql.Database` reads them. The listing token is the credential the provider gives for
//! [`ARM_HOST`], an endpoint's the one it gives for the endpoint: Microsoft Entra tokens only. A
//! next page's link must stay on the Azure Resource Manager URL and an endpoint under
//! [`DOMAIN`] (or the test server's loopback host), so a token never goes elsewhere. The levels
//! and their columns are BIcraft's own; Desktop's Navigator was not compared. See
//! `docs/formats/synapse-workspace.md`.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, ForeignKey, NavEntry, RemoteColumn, RemoteQuery,
    RemoteRows, Source,
};
use bicraft_data::told::Told;
use rustls::ClientConfig;
use serde_json::Value;

use crate::fabric::{self, Client, EntraEndpoint, Next, Page, RestApi};
use crate::{CredentialProvider, Pool, Settings, SqlServerConnector, SqlSource, server};

/// The M function of the Azure Synapse Analytics workspace connector.
pub const FUNCTION: &str = "Synapse.Contents";
/// Azure Resource Manager in Azure's public cloud.
pub const ARM: &str = "https://management.azure.com";
/// The name the credential provider is asked with for Azure Resource Manager's token.
pub const ARM_HOST: &str = "management.azure.com";
/// The domain every Synapse SQL endpoint is under.
pub const DOMAIN: &str = "sql.azuresynapse.net";
/// The navigation name of a workspace's serverless SQL pool.
pub const SERVERLESS: &str = "Built-in";
/// The status of a dedicated SQL pool that can be read.
pub const ONLINE: &str = "Online";

const PRODUCT: &str = "Azure Synapse Analytics";
const SUBSCRIPTIONS_VERSION: &str = "2022-12-01";
const SYNAPSE_VERSION: &str = "2021-06-01";
/// Longest id, name or endpoint taken (characters).
const MAX_NAME: usize = 1024;
/// Longest DNS label: a workspace's name is the first label of its endpoints.
const MAX_LABEL: usize = 63;

/// Azure Resource Manager as the connector reads it.
const ARM_API: RestApi = RestApi {
    product: PRODUCT,
    token_name: ARM_HOST,
    domain: DOMAIN,
    next: Next::Link,
    error: arm_error,
    sign_in: "sign in to Azure Resource Manager (Data source settings › Sign in…, source.sign_in {kind: \
              resourcegraph})",
};

/// A workspace of the listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub name: String,
    /// The resource id's subscription, resource group and name, as the REST API gave them.
    pub subscription: String,
    pub group: String,
    /// `properties.connectivityEndpoints.sql` (the dedicated pools' endpoint).
    pub sql: Option<String>,
    /// `properties.connectivityEndpoints.sqlOnDemand` (the serverless pool's).
    pub serverless: Option<String>,
}

impl Workspace {
    /// The endpoint of the serverless pool or of the dedicated pools: the listing's, else
    /// `<name>-ondemand.sql.azuresynapse.net` or `<name>.sql.azuresynapse.net`.
    pub fn endpoint(&self, serverless: bool) -> String {
        let given = if serverless { &self.serverless } else { &self.sql };
        match given {
            Some(e) => e.clone(),
            None if serverless => format!("{}-ondemand.{DOMAIN}", self.name),
            None => format!("{}.{DOMAIN}", self.name),
        }
    }

    /// The path of its SQL pools' listing, each segment encoded.
    fn pools_path(&self) -> String {
        format!(
            "/subscriptions/{}/resourceGroups/{}/providers/Microsoft.Synapse/workspaces/{}/sqlPools?api-version={SYNAPSE_VERSION}",
            bicraft_env::encode::url_part(&self.subscription),
            bicraft_env::encode::url_part(&self.group),
            bicraft_env::encode::url_part(&self.name)
        )
    }
}

/// A dedicated SQL pool of a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlPool {
    pub name: String,
    /// `properties.status` (`Online`, or another state such as `Paused`).
    pub status: Option<String>,
}

/// A path segment the REST API gave: a name that is not `.` or `..` (it is percent-encoded in
/// paths, which keep dots).
fn segment(text: &str) -> Option<String> {
    name(text).filter(|t| t != "." && t != "..")
}

fn text_of<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key).and_then(Value::as_str)
}

fn name(text: &str) -> Option<String> {
    (!text.trim().is_empty() && text.chars().count() <= MAX_NAME && !text.chars().any(char::is_control))
        .then(|| text.to_string())
}

/// A listing page of Azure Resource Manager: `value`, and `nextLink` in `continuation`.
pub fn page(bytes: &[u8]) -> Result<Page, String> {
    fabric::read_page(bytes, PRODUCT, Next::Link)
}

/// A subscription id of the *Subscriptions - List* answer (`subscriptionId`).
pub fn subscription(v: &Value) -> Option<String> {
    segment(text_of(v, "subscriptionId")?)
}

/// A workspace of the *Workspaces - List* answer: its `name`, the subscription and resource group
/// of its `id` (`/subscriptions/{s}/resourceGroups/{g}/providers/Microsoft.Synapse/workspaces/{name}`)
/// and its SQL endpoints; `None` when the id has another form or the name is not a DNS label.
pub fn workspace(v: &Value) -> Option<Workspace> {
    let n = text_of(v, "name")?;
    if n.is_empty()
        || n.len() > MAX_LABEL
        || n.starts_with('-')
        || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return None;
    }
    let id = text_of(v, "id")?;
    let parts: Vec<&str> = id.strip_prefix('/')?.split('/').collect();
    let [subs, s, groups, g, providers, synapse, workspaces, w] = parts.as_slice() else {
        return None;
    };
    let literal = [
        (*subs, "subscriptions"),
        (*groups, "resourceGroups"),
        (*providers, "providers"),
        (*synapse, "Microsoft.Synapse"),
        (*workspaces, "workspaces"),
    ];
    if !literal.iter().all(|(a, b)| a.eq_ignore_ascii_case(b)) || !w.eq_ignore_ascii_case(n) {
        return None;
    }
    let endpoints = v.get("properties").and_then(|p| p.get("connectivityEndpoints"));
    let endpoint = |k: &str| {
        endpoints
            .and_then(|e| text_of(e, k))
            .map(str::trim)
            .filter(|e| !e.is_empty() && e.len() <= MAX_NAME)
            .map(str::to_string)
    };
    Some(Workspace {
        name: n.to_string(),
        subscription: segment(s)?,
        group: segment(g)?,
        sql: endpoint("sql"),
        serverless: endpoint("sqlOnDemand"),
    })
}

/// A dedicated SQL pool of the *Sql Pools - List By Workspace* answer (`name`,
/// `properties.status`).
pub fn sql_pool(v: &Value) -> Option<SqlPool> {
    Some(SqlPool {
        name: name(text_of(v, "name")?)?,
        status: v
            .get("properties")
            .and_then(|p| text_of(p, "status"))
            .map(|s| s.chars().filter(|c| !c.is_control()).take(64).collect()),
    })
}

/// The error of an HTTP error status: Azure Resource Manager's `error.code` and `error.message`
/// when it gave them; 401 and 403 are credentials errors, 429 a network one.
pub fn arm_error(status: u16, body: &[u8]) -> ConnectError {
    let v: Option<Value> = serde_json::from_slice(body).ok();
    let field = |k: &str| {
        v.as_ref()
            .and_then(|v| v.get("error"))
            .and_then(|e| text_of(e, k))
            .map(|t| t.chars().take(300).collect::<String>())
    };
    let what = match (field("code"), field("message")) {
        (Some(c), Some(m)) => format!("{c}: {m}"),
        (Some(c), None) => c,
        (None, Some(m)) => m,
        (None, None) => format!("HTTP {status}"),
    };
    let (kind, hint) = match status {
        401 | 403 => (
            ConnectErrorKind::Credentials,
            " (sign in to Azure Resource Manager with an account Azure role-based access control lets \
             read the workspaces: Data source settings › Sign in…, source.sign_in {kind: resourcegraph})",
        ),
        429 => (ConnectErrorKind::Network, ""),
        _ => (ConnectErrorKind::DataSource, ""),
    };
    ConnectError::new(kind, format!("{PRODUCT}: {what}{hint}"))
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

fn data_source(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::DataSource, message.into())
}

/// The Azure Synapse Analytics workspace connector ([`Connector`] named `synapse`): the SQL Server
/// connector's credentials, settings and pool, running [`FUNCTION`] only.
pub struct SynapseConnector(SqlServerConnector);

impl SynapseConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self(SqlServerConnector::new(credentials, settings))
    }

    /// The connector keeping its idle connections in `pool` (shared with the session's other
    /// connectors).
    #[must_use]
    pub fn with_pool(self, pool: Pool) -> Self {
        Self(self.0.with_pool(pool))
    }

    /// The connector asking for the workspaces, the tables and their columns only when `told` does not say.
    #[must_use]
    pub fn with_told(self, told: Option<Told>) -> Self {
        Self(self.0.with_told(told))
    }
}

impl Connector for SynapseConnector {
    fn name(&self) -> &'static str {
        "synapse"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    /// `Synapse.Contents(option?)`: Learn documents no option field, so only `null` or an empty
    /// record is taken.
    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if function != FUNCTION {
            return Err(unsupported(format!(
                "`{function}` is not an Azure Synapse Analytics function"
            )));
        }
        if args.len() > 1 {
            return Err(unsupported(format!("{FUNCTION} takes at most 1 argument")));
        }
        match args.first() {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) => {
                if let Some((n, _)) = fields.iter().find(|(_, v)| !matches!(v, Arg::Null)) {
                    return Err(unsupported(format!(
                        "{FUNCTION}: option `{}` is not supported by bicraft (Learn documents no option)",
                        n.chars().take(80).collect::<String>()
                    )));
                }
            }
            Some(_) => return Err(unsupported(format!("{FUNCTION}: the option must be a record"))),
        }
        let c = &self.0;
        Ok(Box::new(SynapseSource {
            client: Client::new(
                &ARM_API,
                &c.settings.arm_api,
                &c.settings,
                Arc::clone(&c.credentials),
            )?
            .with_told(c.told.clone()),
            settings: c.settings.clone(),
            credentials: Arc::clone(&c.credentials),
            tls: c.tls()?,
            pool: c.pool.clone(),
            told: c.told.clone(),
            workspaces: None,
            pools: HashMap::new(),
            inner: HashMap::new(),
        }))
    }
}

/// The navigation tree of one `Synapse.Contents` call: workspaces, their SQL pools, a pool's
/// databases, then a database's tables as `Sql.Database` navigates them.
struct SynapseSource {
    client: Client,
    settings: Settings,
    credentials: CredentialProvider,
    tls: Arc<ClientConfig>,
    pool: Pool,
    told: Option<Told>,
    workspaces: Option<Vec<Workspace>>,
    /// Dedicated SQL pools by workspace name.
    pools: HashMap<String, Vec<SqlPool>>,
    /// The SQL source of each pool reached, by (workspace, pool): the serverless pool's lists its
    /// databases, a dedicated pool's is its one database.
    inner: HashMap<(String, String), SqlSource>,
}

/// The one entry named `n`; none or two are errors.
fn one<'a, T>(list: &'a [T], n: &str, of: impl Fn(&T) -> &str, what: &str) -> Result<&'a T, ConnectError> {
    let mut found = list.iter().filter(|x| of(x) == n);
    match (found.next(), found.next()) {
        (Some(x), None) => Ok(x),
        (None, _) => Err(data_source(format!("{PRODUCT}: no {what} `{n}`"))),
        (Some(_), Some(_)) => Err(data_source(format!("{PRODUCT}: two {what}s are named `{n}`"))),
    }
}

impl SynapseSource {
    fn workspaces(&mut self) -> Result<Vec<Workspace>, ConnectError> {
        if let Some(w) = &self.workspaces {
            return Ok(w.clone());
        }
        let subscriptions: Vec<String> = self
            .client
            .list(&format!("/subscriptions?api-version={SUBSCRIPTIONS_VERSION}"))?
            .iter()
            .filter_map(subscription)
            .collect();
        let mut list = Vec::new();
        for s in subscriptions {
            let path = format!(
                "/subscriptions/{}/providers/Microsoft.Synapse/workspaces?api-version={SYNAPSE_VERSION}",
                bicraft_env::encode::url_part(&s)
            );
            list.extend(self.client.list(&path)?.iter().filter_map(workspace));
            if list.len() > fabric::MAX_ENTRIES {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{PRODUCT}: more than {} workspaces", fabric::MAX_ENTRIES),
                ));
            }
        }
        self.workspaces = Some(list.clone());
        Ok(list)
    }

    fn workspace(&mut self, ws: &str) -> Result<Workspace, ConnectError> {
        let all = self.workspaces()?;
        Ok(one(&all, ws, |w| w.name.as_str(), "workspace")?.clone())
    }

    fn pools(&mut self, w: &Workspace) -> Result<Vec<SqlPool>, ConnectError> {
        if let Some(p) = self.pools.get(&w.name) {
            return Ok(p.clone());
        }
        let list: Vec<SqlPool> = self
            .client
            .list(&w.pools_path())?
            .iter()
            .filter_map(sql_pool)
            .collect();
        self.pools.insert(w.name.clone(), list.clone());
        Ok(list)
    }

    /// The SQL source of pool `pool` of workspace `ws`, made at first use (no connection opens
    /// before a listing or a query needs it). A dedicated pool whose status is not `Online` is
    /// an error naming the status.
    fn inner(&mut self, ws: &str, pool: &str) -> Result<&mut SqlSource, ConnectError> {
        let key = (ws.to_string(), pool.to_string());
        if !self.inner.contains_key(&key) {
            let w = self.workspace(ws)?;
            let serverless = pool == SERVERLESS;
            let database = if serverless {
                None
            } else {
                let pools = self.pools(&w)?;
                let p = one(&pools, pool, |p| p.name.as_str(), "SQL pool")?;
                if let Some(s) = p.status.as_deref().filter(|s| *s != ONLINE) {
                    return Err(data_source(format!(
                        "{PRODUCT}: the dedicated SQL pool `{pool}` of workspace `{ws}` is {s}, not {ONLINE}: \
                         resume it to read its tables"
                    )));
                }
                Some(p.name.clone())
            };
            let text = w.endpoint(serverless);
            let srv = server::parse(&text).map_err(|e| {
                data_source(format!(
                    "{PRODUCT}: the SQL endpoint of workspace `{ws}` is not a host ({e})"
                ))
            })?;
            if srv.instance.is_some() || !self.client.endpoint_allowed(&srv.host) {
                return Err(data_source(format!(
                    "{PRODUCT}: the SQL endpoint of workspace `{ws}` is not under {DOMAIN}; bicraft sends no \
                     token there"
                )));
            }
            let source = fabric::entra_source(
                EntraEndpoint {
                    server: srv,
                    text,
                    database,
                    hierarchical: false,
                },
                &self.settings,
                &self.credentials,
                (&self.tls, &self.pool, &self.told),
                (ARM_API.product, ARM_API.domain.to_string()),
            );
            self.inner.insert(key.clone(), source);
        }
        self.inner
            .get_mut(&key)
            .ok_or_else(|| fabric::net(format!("{PRODUCT}: no connection")))
    }

    /// The pool source a path at or below a database is in, and where the path inside that
    /// source starts: after the database for a dedicated pool (its source is that database),
    /// at the database for the serverless pool (its source lists the databases).
    fn split(&mut self, path: &[String]) -> Result<(&mut SqlSource, usize), ConnectError> {
        let [ws, pool, db, ..] = path else {
            return Err(unsupported(format!(
                "{FUNCTION}: name a workspace, a SQL pool and a database first"
            )));
        };
        if pool == SERVERLESS {
            return Ok((self.inner(ws, pool)?, 2));
        }
        if db != pool {
            return Err(data_source(format!(
                "{PRODUCT}: the dedicated SQL pool `{pool}` has no database `{db}` (its database is `{pool}`)"
            )));
        }
        Ok((self.inner(ws, pool)?, 3))
    }

    /// `q` with its paths inside the pool source of its table.
    fn local(&mut self, q: &RemoteQuery) -> Result<(&mut SqlSource, RemoteQuery), ConnectError> {
        let prefix = q.table.get(..3).map(<[String]>::to_vec).unwrap_or_default();
        let (source, start) = self.split(&q.table)?;
        let mut local = q.clone();
        local.table = q.table.get(start..).map(<[String]>::to_vec).unwrap_or_default();
        for j in &mut local.joins {
            if !j.table.starts_with(&prefix) {
                return Err(unsupported(format!(
                    "{PRODUCT}: a join across databases is not folded"
                )));
            }
            j.table = j.table.get(start..).map(<[String]>::to_vec).unwrap_or_default();
        }
        Ok((source, local))
    }
}

impl Source for SynapseSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        match path {
            // the serverless pool's databases need no listing
            [ws, pool] if pool == SERVERLESS => self.inner(ws, pool)?.lookup(&[], name, kind),
            [_, _, _, ..] => {
                let (s, start) = self.split(path)?;
                s.lookup(path.get(start..).unwrap_or_default(), name, kind)
            }
            _ => Ok(None),
        }
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        let entry = |name: String, kind: &str, fields: Vec<(String, String)>| NavEntry {
            name,
            kind: kind.into(),
            leaf: false,
            fields,
        };
        match path {
            [] => Ok(self
                .workspaces()?
                .into_iter()
                .map(|w| entry(w.name, "Workspace", Vec::new()))
                .collect()),
            [ws] => {
                let w = self.workspace(ws)?;
                let status = |s: String| vec![("Status".to_string(), s)];
                let mut out = vec![entry(
                    SERVERLESS.into(),
                    "ServerlessSqlPool",
                    status(String::new()),
                )];
                out.extend(
                    self.pools(&w)?
                        .into_iter()
                        .map(|p| entry(p.name, "DedicatedSqlPool", status(p.status.unwrap_or_default()))),
                );
                Ok(out)
            }
            [ws, pool] => {
                let s = self.inner(ws, pool)?;
                if pool == SERVERLESS {
                    s.list(&[])
                } else {
                    Ok(vec![entry(pool.clone(), "Database", Vec::new())])
                }
            }
            _ => {
                let (s, start) = self.split(path)?;
                s.list(path.get(start..).unwrap_or_default())
            }
        }
    }

    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        match path {
            [_] => &["Status"],
            [_, _, _] => &["Schema", "Item"],
            _ => &[],
        }
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let (s, start) = self.split(path)?;
        s.columns(path.get(start..).unwrap_or_default())
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let (s, local) = self.local(q)?;
        s.fetch(&local, max_rows)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let (s, local) = self.local(q)?;
        s.native(&local)
    }

    fn folds_sort(&self) -> bool {
        true
    }

    fn folds_group(&self) -> bool {
        true
    }

    fn folds_products(&self) -> bool {
        true
    }

    fn folds_text_order(&self) -> bool {
        true
    }

    /// The foreign keys inside each database the tables are in, their paths from the root.
    fn foreign_keys(&mut self, tables: &[Vec<String>]) -> Result<Option<Vec<ForeignKey>>, ConnectError> {
        let mut databases: Vec<Vec<String>> = Vec::new();
        for t in tables {
            if let Some(p) = t.get(..3)
                && !databases.iter().any(|d| d.as_slice() == p)
            {
                databases.push(p.to_vec());
            }
        }
        let mut out = Vec::new();
        for db in databases {
            let (s, start) = self.split(&db)?;
            let local: Vec<Vec<String>> = tables
                .iter()
                .filter(|t| t.starts_with(&db))
                .filter_map(|t| t.get(start..).map(<[String]>::to_vec))
                .collect();
            let above = db.get(..start).unwrap_or_default().to_vec();
            let full = |p: Vec<String>| above.iter().cloned().chain(p).collect::<Vec<String>>();
            for k in s.foreign_keys(&local)?.unwrap_or_default() {
                out.push(ForeignKey {
                    table: full(k.table),
                    columns: k.columns,
                    to_table: full(k.to_table),
                    to_columns: k.to_columns,
                });
            }
        }
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers_are_read_defensively() {
        let w = workspace(&json!({
            "id": "/subscriptions/s-1/resourceGroups/rg (1)/providers/Microsoft.Synapse/workspaces/ws1",
            "name": "ws1",
            "properties": {"connectivityEndpoints": {"sql": "ws1.sql.azuresynapse.net"}}
        }))
        .unwrap();
        assert_eq!(w.endpoint(false), "ws1.sql.azuresynapse.net");
        assert_eq!(w.endpoint(true), "ws1-ondemand.sql.azuresynapse.net");
        assert!(w.pools_path().contains("/resourceGroups/rg%20%281%29/"));
        // an id of another form, or a name that is no DNS label, drops the entry
        for bad in [
            json!({"id": "/subscriptions/s/resourceGroups/g/providers/Microsoft.Sql/servers/ws1", "name": "ws1"}),
            json!({"id": "/subscriptions/s/resourceGroups/g/providers/Microsoft.Synapse/workspaces/other", "name": "ws1"}),
            json!({"id": "/subscriptions/s/resourceGroups/g/providers/Microsoft.Synapse/workspaces/a.b", "name": "a.b"}),
            json!({"id": "/subscriptions/../resourceGroups/g/providers/Microsoft.Synapse/workspaces/w/x", "name": "w"}),
        ] {
            assert!(workspace(&bad).is_none(), "{bad}");
        }
        assert_eq!(
            sql_pool(&json!({"name": "dw", "properties": {"status": "Paused"}}))
                .unwrap()
                .status
                .as_deref(),
            Some("Paused")
        );
        let p = page(br#"{"value":[],"nextLink":"https://management.azure.com/x?$skipToken=a"}"#).unwrap();
        assert!(p.continuation.is_some());
        assert!(page(br#"{"value":[],"nextLink":7}"#).is_err());
        let e = arm_error(
            403,
            br#"{"error":{"code":"AuthorizationFailed","message":"no access"}}"#,
        );
        assert_eq!(e.kind, ConnectErrorKind::Credentials);
        assert!(
            e.message.contains("AuthorizationFailed: no access"),
            "{}",
            e.message
        );
        assert_eq!(arm_error(500, b"<html>").kind, ConnectErrorKind::DataSource);
    }
}
