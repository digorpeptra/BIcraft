//! A scripted Fabric REST server on 127.0.0.1 for tests (feature `fake-server`): it answers the
//! listings the Warehouse, Lakehouse, SQL database and SQL analytics endpoint entries call, as
//! Microsoft Learn's Fabric REST API reference describes them (`GET /v1/workspaces`,
//! `GET /v1/workspaces/{id}/warehouses`, `…/lakehouses` and `…/sqlDatabases`, each entry's `id`
//! and `displayName`, a warehouse's `properties.connectionString`, a lakehouse's
//! `properties.sqlEndpointProperties`, a SQL database's `properties.serverFqdn` and
//! `databaseName`, the latter `<displayName>-<id>`), a few
//! entries per page with a `continuationToken` naming the next one. A request without the
//! script's bearer token gets HTTP 401 with an `errorCode`. It also answers the Azure Resource
//! Manager listings `Synapse.Contents` calls (`GET /subscriptions`, a subscription's
//! `Microsoft.Synapse/workspaces`, a workspace's `sqlPools`, each with an `api-version`), a few
//! entries per page with a `nextLink` naming the next one, and ARM's `{"error": {code, message}}`
//! errors. Written for these tests; no Fabric
//! or Azure service is involved.
//!
//! Role: serve connector (test)

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

/// A warehouse or lakehouse of the fake.
#[derive(Debug, Clone)]
pub struct Item {
    pub workspace: String,
    /// `Warehouse`, `Lakehouse` or `SQLDatabase`.
    pub kind: String,
    pub id: String,
    pub name: String,
    /// The SQL connection string the listing gives.
    pub endpoint: String,
    /// A lakehouse's SQL analytics endpoint `provisioningStatus`.
    pub status: String,
}

impl Item {
    pub fn new(workspace: &str, kind: &str, id: &str, name: &str, endpoint: &str) -> Self {
        Self {
            workspace: workspace.into(),
            kind: kind.into(),
            id: id.into(),
            name: name.into(),
            endpoint: endpoint.into(),
            status: "Success".into(),
        }
    }
}

/// What the fake serves.
#[derive(Debug, Clone)]
pub struct Script {
    pub token: String,
    /// Workspaces: (id, displayName).
    pub workspaces: Vec<(String, String)>,
    pub items: Vec<Item>,
    /// Most entries on one page.
    pub page_size: usize,
    /// Every page names a next one, forever.
    pub endless: bool,
    /// Azure Resource Manager: the subscription ids it lists.
    pub subscriptions: Vec<String>,
    /// Azure Resource Manager: the Synapse workspaces it lists.
    pub synapse: Vec<SynapseWorkspace>,
    /// The host a `nextLink` names instead of the request's own (a link elsewhere).
    pub next_host: Option<String>,
}

impl Script {
    pub fn new(token: &str, workspaces: &[(&str, &str)], items: Vec<Item>) -> Self {
        Self {
            token: token.into(),
            workspaces: workspaces
                .iter()
                .map(|(i, n)| (i.to_string(), n.to_string()))
                .collect(),
            items,
            page_size: 2,
            endless: false,
            subscriptions: Vec::new(),
            synapse: Vec::new(),
            next_host: None,
        }
    }
}

/// An Azure Synapse Analytics workspace of the fake's Azure Resource Manager listings.
#[derive(Debug, Clone)]
pub struct SynapseWorkspace {
    pub subscription: String,
    pub group: String,
    pub name: String,
    /// `connectivityEndpoints.sql` and `.sqlOnDemand`.
    pub sql: String,
    pub serverless: String,
    /// Dedicated SQL pools: (name, `properties.status`).
    pub pools: Vec<(String, String)>,
}

/// What the server saw.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// Each request's target (path and query string).
    pub requests: Vec<String>,
    /// Whether each request carried the script's bearer token.
    pub signed: Vec<bool>,
}

/// A running server (it stops with the test process).
pub struct FakeFabric {
    port: u16,
    seen: Arc<Mutex<Seen>>,
}

impl FakeFabric {
    /// The API base URL clients use: `http://127.0.0.1:<port>/v1`.
    pub fn api(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    /// The Azure Resource Manager base URL clients use: `http://127.0.0.1:<port>`.
    pub fn arm(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn seen(&self) -> Seen {
        match self.seen.lock() {
            Ok(s) => s.clone(),
            Err(p) => p.into_inner().clone(),
        }
    }
}

/// Starts a server answering with `script`.
pub fn start(script: Script) -> std::io::Result<FakeFabric> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s2 = Arc::clone(&seen);
    let script = Arc::new(script);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (script, seen) = (Arc::clone(&script), Arc::clone(&s2));
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(conn, &script, &seen);
            });
        }
    });
    Ok(FakeFabric { port, seen })
}

/// The REST API's collection of the items of type `kind`.
fn collection(kind: &str) -> &'static str {
    match kind {
        "Warehouse" => "warehouses",
        "Lakehouse" => "lakehouses",
        "SQLDatabase" => "sqlDatabases",
        _ => "",
    }
}

/// The entries of `target`'s listing, or `None` for an unknown path.
fn listing(script: &Script, path: &str) -> Option<Vec<Value>> {
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match parts.as_slice() {
        ["v1", "workspaces"] => Some(
            script
                .workspaces
                .iter()
                .map(|(id, name)| json!({"id": id, "displayName": name, "type": "Workspace"}))
                .collect(),
        ),
        ["v1", "workspaces", ws, wanted @ ("warehouses" | "lakehouses" | "sqlDatabases")] => Some(
            script
                .items
                .iter()
                .filter(|i| i.workspace == *ws)
                .filter(|i| collection(&i.kind) == *wanted)
                .map(|i| {
                    let properties = match i.kind.as_str() {
                        "Warehouse" => {
                            json!({"connectionString": i.endpoint, "collationType": "Latin1_General_100_BIN2_UTF8"})
                        }
                        "SQLDatabase" => {
                            let database = format!("{}-{}", i.name, i.id);
                            json!({"connectionString": format!(
                                "Data Source={};Initial Catalog={database};Multiple Active Result Sets=False;Connect Timeout=30;Encrypt=True;Trust Server Certificate=False",
                                i.endpoint), "databaseName": database, "serverFqdn": i.endpoint})
                        }
                        _ => json!({"oneLakeTablesPath": "https://onelake.example/Tables", "sqlEndpointProperties": {
                            "connectionString": i.endpoint, "id": format!("{}-sql", i.id),
                            "provisioningStatus": i.status}}),
                    };
                    json!({"id": i.id, "type": i.kind, "displayName": i.name, "workspaceId": ws,
                           "properties": properties})
                })
                .collect(),
        ),
        _ => None,
    }
}

/// The entries of an Azure Resource Manager listing at `path`, or `None` for an unknown path.
fn arm_listing(script: &Script, path: &str) -> Option<Vec<Value>> {
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match parts.as_slice() {
        ["subscriptions"] => Some(
            script
                .subscriptions
                .iter()
                .map(|s| json!({"id": format!("/subscriptions/{s}"), "subscriptionId": s, "displayName": s, "state": "Enabled"}))
                .collect(),
        ),
        ["subscriptions", s, "providers", "Microsoft.Synapse", "workspaces"] => Some(
            script
                .synapse
                .iter()
                .filter(|w| w.subscription == *s)
                .map(|w| {
                    json!({
                        "id": format!("/subscriptions/{s}/resourceGroups/{}/providers/Microsoft.Synapse/workspaces/{}", w.group, w.name),
                        "name": w.name,
                        "type": "Microsoft.Synapse/workspaces",
                        "location": "westeurope",
                        "properties": {"connectivityEndpoints": {"dev": format!("https://{}.dev.azuresynapse.net", w.name),
                            "sql": w.sql, "sqlOnDemand": w.serverless}, "provisioningState": "Succeeded"}
                    })
                })
                .collect(),
        ),
        ["subscriptions", s, "resourceGroups", g, "providers", "Microsoft.Synapse", "workspaces", n, "sqlPools"] => {
            let w = script
                .synapse
                .iter()
                .find(|w| w.subscription == *s && w.group == *g && w.name == *n)?;
            Some(
                w.pools
                    .iter()
                    .map(|(name, status)| {
                        json!({"id": format!("{}/sqlPools/{name}", path.trim_end_matches("/sqlPools")), "name": name,
                               "type": "Microsoft.Synapse/workspaces/sqlPools", "sku": {"name": "DW100c"},
                               "properties": {"status": status, "provisioningState": "Succeeded"}})
                    })
                    .collect(),
            )
        }
        _ => None,
    }
}

/// An Azure Resource Manager answer to `path?query`: 401 without the token, else a page of the
/// listing from `$skipToken`, its `nextLink` on `host` (or the script's `next_host`).
fn arm(script: &Script, signed: bool, host: &str, path: &str, query: &str) -> (u16, Value) {
    let error = |code: &str, message: &str| json!({"error": {"code": code, "message": message}});
    if !signed {
        return (
            401,
            error("InvalidAuthenticationToken", "The access token is invalid."),
        );
    }
    let param = |k: &str| {
        query
            .split('&')
            .find_map(|p| p.strip_prefix(k).and_then(|v| v.strip_prefix('=')))
    };
    let Some(version) = param("api-version") else {
        return (
            400,
            error(
                "MissingApiVersionParameter",
                "The api-version query parameter is required.",
            ),
        );
    };
    let Some(all) = arm_listing(script, path) else {
        return (404, error("ResourceNotFound", "The resource was not found."));
    };
    let start: usize = param("$skipToken")
        .and_then(|t| t.strip_prefix('p'))
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let size = script.page_size.max(1);
    let end = start.saturating_add(size).min(all.len());
    let values: Vec<Value> = all.get(start.min(end)..end).unwrap_or_default().to_vec();
    let next = if script.endless {
        Some(start.saturating_add(size))
    } else {
        (end < all.len()).then_some(end)
    };
    let mut v = json!({"value": values});
    if let Some(n) = next {
        let host = script.next_host.as_deref().unwrap_or(host);
        v["nextLink"] = json!(format!(
            "http://{host}{path}?api-version={version}&$skipToken=p{n}"
        ));
    }
    (200, v)
}

fn serve(conn: TcpStream, script: &Script, seen: &Mutex<Seen>) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut out = conn.try_clone()?;
    let mut r = BufReader::new(conn);
    let mut line = String::new();
    if r.read_line(&mut line)? == 0 {
        return Ok(());
    }
    let target = line.split_whitespace().nth(1).unwrap_or("").to_string();
    let (mut auth, mut host) = (String::new(), String::new());
    for _ in 0..100 {
        let mut l = String::new();
        if r.read_line(&mut l)? == 0 || l.trim().is_empty() {
            break;
        }
        if let Some((n, v)) = l.split_once(':')
            && n.trim().eq_ignore_ascii_case("authorization")
        {
            auth = v.trim().to_string();
        } else if let Some((n, v)) = l.split_once(':')
            && n.trim().eq_ignore_ascii_case("host")
        {
            host = v.trim().to_string();
        }
    }
    let signed = auth == format!("Bearer {}", script.token);
    if let Ok(mut s) = seen.lock() {
        s.requests.push(target.clone());
        s.signed.push(signed);
    }
    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let (status, body) = if path.starts_with("/subscriptions") {
        arm(script, signed, &host, path, query)
    } else if !signed {
        (
            401,
            json!({"requestId": "fake", "errorCode": "TokenExpired", "message": "Access token has expired, resubmit with a new access token"}),
        )
    } else {
        match listing(script, path) {
            None => (
                404,
                json!({"requestId": "fake", "errorCode": "EntityNotFound", "message": "The requested resource could not be found"}),
            ),
            Some(all) => {
                let start: usize = query
                    .strip_prefix("continuationToken=p")
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0);
                let size = script.page_size.max(1);
                let end = start.saturating_add(size).min(all.len());
                let values: Vec<Value> = all.get(start.min(end)..end).unwrap_or_default().to_vec();
                let next = if script.endless {
                    Some(format!("p{}", start.saturating_add(size)))
                } else {
                    (end < all.len()).then(|| format!("p{end}"))
                };
                let mut v = json!({"value": values});
                if let Some(n) = next {
                    v["continuationToken"] = json!(n);
                    v["continuationUri"] = json!(format!("{path}?continuationToken={n}"));
                }
                (200, v)
            }
        }
    };
    let text = body.to_string();
    write!(
        out,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    )?;
    out.flush()
}
