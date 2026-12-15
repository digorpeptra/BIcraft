//! The Spark, Impala and Hive LLAP connectors of the session (G21): their credentials, held in
//! memory for the session by `source.credentials {kind: spark | impala | hivellap |
//! azurehivellap}` (never written to a file, a journal, a log or an answer), the connectors
//! `allow_connectors: ["spark"]`, `["impala"]`, `["hivellap"]` and `["azurehivellap"]` register
//! (`refresh::connectors`), and `source.navigate` of those kinds.
//!
//! A server's credentials are looked up by its normalized name (`host:port`), then in the
//! environment variables `BICRAFT_SPARK_USER` / `_PASSWORD`, `BICRAFT_IMPALA_…`,
//! `BICRAFT_HIVELLAP_…` or `BICRAFT_AZUREHIVELLAP_…`. Impala also takes anonymous access, stored
//! as such. They are read when a connection opens. See docs/formats/hiveserver2.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_data::{Limits, SourceOptions};
use bicraft_hive::{Credential, Flavor, HiveConnector, Password, Settings, server};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// The stored credentials: by connector name and normalized server.
type Store = HashMap<(&'static str, String), Option<Credential>>;

/// Credentials by connector and normalized server name, shared by the connectors of the
/// session; `None` is Impala's anonymous access.
#[derive(Clone, Default)]
pub struct HiveCredentials(Arc<Mutex<Store>>);

impl std::fmt::Debug for HiveCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "HiveCredentials({n} servers)")
    }
}

impl HiveCredentials {
    fn map(&self) -> std::sync::MutexGuard<'_, Store> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    /// Stores the credential of `server` (`None`: anonymous access).
    pub fn set(&self, flavor: Flavor, server: &str, c: Option<Credential>) {
        self.map().insert((flavor.name(), key(flavor, server)), c);
    }

    pub fn clear(&self, flavor: Flavor, server: &str) -> bool {
        self.map().remove(&(flavor.name(), key(flavor, server))).is_some()
    }

    /// The stored credential: `Some(None)` is anonymous access.
    pub fn get(&self, flavor: Flavor, server: &str) -> Option<Option<Credential>> {
        self.map().get(&(flavor.name(), key(flavor, server))).cloned()
    }
}

/// The connector named `kind` (`spark`, `impala`, `hivellap`, `azurehivellap`).
pub(crate) fn flavor(kind: &str) -> Option<Flavor> {
    Flavor::ALL.into_iter().find(|f| f.name() == kind)
}

/// Whether a server text is a URL of Thrift over HTTP.
fn is_http(text: &str) -> bool {
    let t = text.trim().to_ascii_lowercase();
    t.starts_with("http://") || t.starts_with("https://")
}

/// The name credentials are kept under: `host:port`, lower case (a Spark or Hive LLAP URL's host
/// and port; an Azure HDInsight server is always a URL).
pub(crate) fn key(flavor: Flavor, text: &str) -> String {
    match flavor {
        Flavor::Spark if is_http(text) => server::key(text, true, server::SPARK_HTTP_PORT),
        Flavor::Spark => server::key(text, false, server::SPARK_PORT),
        Flavor::Impala => server::key(text, false, server::IMPALA_PORT),
        Flavor::HiveLlap if is_http(text) => server::key(text, true, server::HIVE_LLAP_HTTP_PORT),
        Flavor::HiveLlap => server::key(text, false, server::HIVE_LLAP_PORT),
        Flavor::AzureHiveLlap => server::key(text, true, server::AZURE_HIVE_LLAP_PORT),
    }
}

/// The server text checked as the connector reads it.
fn check_server(flavor: Flavor, text: &str) -> Result<(), String> {
    let product = flavor.product();
    match flavor {
        Flavor::Spark if is_http(text) => server::parse_http(text, product),
        Flavor::Spark => server::parse_tcp(text, product, server::SPARK_PORT),
        Flavor::Impala => server::parse_tcp(text, product, server::IMPALA_PORT),
        Flavor::HiveLlap if is_http(text) => {
            server::parse_http_at(text, product, server::HIVE_LLAP_HTTP_PORT, server::HTTP_PATH)
        }
        Flavor::HiveLlap => server::parse_tcp(text, product, server::HIVE_LLAP_PORT),
        Flavor::AzureHiveLlap => server::parse_http_at(
            text,
            product,
            server::AZURE_HIVE_LLAP_PORT,
            server::AZURE_HTTP_PATH,
        ),
    }
    .map(|_| ())
}

/// The Get data entry that stores credentials for `flavor`.
fn entry(flavor: Flavor) -> &'static str {
    match flavor {
        Flavor::Spark => "Spark",
        Flavor::Impala => "Impala",
        Flavor::HiveLlap => "Hive LLAP",
        Flavor::AzureHiveLlap => "Azure HDInsight Interactive Query",
    }
}

/// The credentials of `server`: the session's, else the environment's.
fn credential(store: &HiveCredentials, flavor: Flavor, server: &str) -> Result<Option<Credential>, String> {
    if let Some(c) = store.get(flavor, server) {
        return Ok(c);
    }
    let (user_var, password_var) = (flavor.env_var("USER"), flavor.env_var("PASSWORD"));
    let user = bicraft_env::var(&user_var).ok().filter(|u| !u.trim().is_empty());
    let password = bicraft_env::var(&password_var).ok();
    match (user, password) {
        (Some(user), Some(password)) => Ok(Some(Credential {
            user,
            password: Password::new(&password),
        })),
        _ => Err(format!(
            "no {} credentials for `{server}`: enter them in Get data › {} (source.credentials), or \
             set {user_var} and {password_var} in the shell that runs bicraft; they are kept in memory \
             only, never stored",
            flavor.product(),
            entry(flavor)
        )),
    }
}

/// The connector of the session for `flavor`.
pub(crate) fn connector(s: &Session, flavor: Flavor) -> Result<Arc<HiveConnector>, String> {
    crate::sandbox::require_network(s, &format!("the {} connector", flavor.product()))?;
    let settings = match &s.hive_settings {
        Some(st) => st.clone(),
        None => Settings::from_env(flavor)?,
    };
    let store = s.hive_credentials.clone();
    Ok(Arc::new(HiveConnector::new(
        flavor,
        Arc::new(move |server: &str| credential(&store, flavor, server)),
        settings,
    )))
}

/// `source.credentials {kind: spark | impala | hivellap | azurehivellap, server, user?, password?,
/// authentication?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value, flavor: Flavor) -> Result<Value, String> {
    allow(
        p,
        &["kind", "server", "authentication", "user", "password", "clear"],
    )?;
    let kind = flavor.name();
    let product = flavor.product();
    let server = str_param(p, "server")?;
    check_server(flavor, server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.hive_credentials.clear(flavor, server);
        return Ok(json!({"kind": kind, "server": key(flavor, server), "stored": false, "cleared": cleared}));
    }
    match (
        flavor,
        opt_str(p, "authentication")?
            .map(str::to_ascii_lowercase)
            .as_deref(),
    ) {
        (_, None | Some("database")) => {}
        (Flavor::Impala, Some("anonymous")) => {
            if p.get("user").is_some() || p.get("password").is_some() {
                return Err("anonymous access takes no `user` or `password`".into());
            }
            s.hive_credentials.set(flavor, server, None);
            return Ok(
                json!({"kind": kind, "server": key(flavor, server), "authentication": "anonymous", "stored": true}),
            );
        }
        (_, Some(other)) => {
            let expected = match flavor {
                Flavor::Impala => "database (a user name and password) or anonymous",
                _ => "database: a user name and password",
            };
            return Err(format!(
                "unknown `authentication` `{other}` for {product} (expected {expected}; Windows sign-in is not supported)"
            ));
        }
    }
    let user = str_param(p, "user")?;
    if user.trim().is_empty() || user.chars().count() > 255 || user.contains('\0') {
        return Err(format!(
            "`user` must be a {product} user name of 1 to 255 characters"
        ));
    }
    let password = match p.get("password") {
        None | Some(Value::Null) => "",
        Some(Value::String(pw)) => pw.as_str(),
        Some(_) => return Err("`password` must be text".into()),
    };
    if password.is_empty() {
        return Err(format!(
            "`password` is required: {product} signs in with a user name and its password"
        ));
    }
    if password.chars().count() > 1024 || password.contains('\0') {
        return Err("`password` is longer than 1024 characters or holds a NUL character".into());
    }
    s.hive_credentials.set(
        flavor,
        server,
        Some(Credential {
            user: user.to_string(),
            password: Password::new(password),
        }),
    );
    Ok(json!({"kind": kind, "server": key(flavor, server), "authentication": "database", "stored": true}))
}

/// `source.navigate {kind: spark, server, protocol?: standard | http, hierarchical?}`, `{kind: impala,
/// server}`, `{kind: hivellap, server, database, protocol?: standard | http}` and `{kind:
/// azurehivellap, server, database}`: the tables and views of a Spark or Impala server or of a
/// Hive LLAP database through its connector (network access to the server named; the
/// credentials of the session's `source.credentials`, else of the environment).
pub(crate) fn source_navigate(s: &Session, p: &Value, flavor: Flavor) -> Result<Value, String> {
    let kind = flavor.name();
    let product = flavor.product();
    match flavor {
        Flavor::Spark => allow(p, &["kind", "server", "protocol", "hierarchical"])?,
        Flavor::Impala => allow(p, &["kind", "server"])?,
        Flavor::HiveLlap => allow(p, &["kind", "server", "database", "protocol"])?,
        Flavor::AzureHiveLlap => allow(p, &["kind", "server", "database"])?,
    }
    let server = str_param(p, "server")?.trim();
    if server.is_empty() {
        return Err(format!("`server` must name a {product} server"));
    }
    let http = match opt_str(p, "protocol")?.map(str::to_ascii_lowercase).as_deref() {
        None | Some("standard") => false,
        Some("http") => true,
        Some(other) => {
            return Err(format!(
                "unknown `protocol` `{other}` (expected standard or http)"
            ));
        }
    };
    // Desktop's view by database (`HierarchicalNavigation=true`), Spark only
    let hierarchical = match p.get("hierarchical") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("`hierarchical` must be true or false".into()),
    };
    let database = if flavor.has_database() {
        let d = str_param(p, "database")?.trim();
        if d.is_empty() {
            return Err(format!("`database` must name a {product} database"));
        }
        Some(d)
    } else {
        None
    };
    match flavor {
        Flavor::Spark if http => server::parse_http(server, product).map(|_| ())?,
        Flavor::HiveLlap if http => {
            server::parse_http_at(server, product, server::HIVE_LLAP_HTTP_PORT, server::HTTP_PATH)
                .map(|_| ())?
        }
        _ => check_server(flavor, server)?,
    }
    let (connectors, _) = crate::refresh::connectors(s, &[kind.to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(crate::get_data::culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let nav = bicraft_data::m::navigate::hive_llap;
    let database = database.unwrap_or_default();
    let (items, stopped) = match flavor {
        Flavor::Spark => bicraft_data::m::navigate::spark(server, http, hierarchical, &opts),
        Flavor::Impala => bicraft_data::m::navigate::impala(server, &opts),
        Flavor::HiveLlap => nav(
            bicraft_data::m::navigate::hive_llap_source(server, database, http),
            &opts,
        ),
        Flavor::AzureHiveLlap => nav(
            bicraft_data::m::navigate::azure_hive_llap_source(server, database),
            &opts,
        ),
    }
    .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    let mut out = json!({
        "kind": kind,
        "server": server,
        "items": items,
        "truncated": truncated,
        "allow_connectors": [kind],
    });
    if matches!(flavor, Flavor::Spark | Flavor::HiveLlap) {
        out["protocol"] = json!(if http { "http" } else { "standard" });
    }
    if flavor == Flavor::Spark {
        out["hierarchical"] = json!(hierarchical);
    }
    if flavor.has_database() {
        out["database"] = json!(database);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        assert_eq!(
            key(Flavor::Impala, " Impala.example.com "),
            "impala.example.com:21050"
        );
        assert_eq!(key(Flavor::Spark, "srv"), "srv:10000");
        assert_eq!(key(Flavor::Spark, "HTTPS://Srv/cliservice"), "srv:443");
        let c = HiveCredentials::default();
        c.set(
            Flavor::Spark,
            "srv",
            Some(Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            }),
        );
        assert!(c.get(Flavor::Spark, "SRV:10000").is_some());
        // the same host is another source for Impala
        assert!(c.get(Flavor::Impala, "srv:10000").is_none());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert_eq!(key(Flavor::HiveLlap, "Llap"), "llap:10500");
        assert_eq!(key(Flavor::HiveLlap, "http://llap"), "llap:10501");
        assert_eq!(
            key(Flavor::AzureHiveLlap, "c.azurehdinsight.net"),
            "c.azurehdinsight.net:443"
        );
        assert_eq!(flavor("azurehivellap"), Some(Flavor::AzureHiveLlap));
        assert!(c.clear(Flavor::Spark, "srv"));
        assert!(c.get(Flavor::Spark, "srv").is_none());
    }
}
