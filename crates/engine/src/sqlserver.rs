//! The SQL Server connector of the session (lot 11): its credentials, held in memory for the
//! session by `source.credentials` (never written to a file, a journal, a log or an answer), and
//! the connector `allow_connectors: ["sqlserver"]` registers (`refresh::connectors`).
//!
//! A server's credentials are looked up by its normalized name (host, port, instance), then in
//! the environment variables `BICRAFT_SQLSERVER_USER` / `BICRAFT_SQLSERVER_PASSWORD`. They are
//! read when a connection opens. Every connector of the session shares the session's pool of
//! idle connections (`Session::sql_pool`), so the evaluations of a visual log in once. See
//! docs/formats/tds.md and docs/dev/mcp.md, "Get data".

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_sqlserver::synapse::SynapseConnector;
use bicraft_sqlserver::{Credential, Password, Settings, SqlServerConnector};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Credentials by normalized server name, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct SqlCredentials(Arc<Mutex<HashMap<String, Credential>>>);

impl std::fmt::Debug for SqlCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "SqlCredentials({n} servers)")
    }
}

impl SqlCredentials {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Credential>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, server: &str, c: Credential) {
        self.map().insert(key(server), c);
    }

    pub fn clear(&self, server: &str) -> bool {
        self.map().remove(&key(server)).is_some()
    }

    pub fn get(&self, server: &str) -> Option<Credential> {
        self.map().get(&key(server)).cloned()
    }
}

/// The name credentials are kept under: `host[\instance][,port]`, lower case.
pub(crate) fn key(server: &str) -> String {
    match bicraft_sqlserver::server::parse(server) {
        Ok(s) => {
            let mut k = s.host;
            if let Some(i) = s.instance {
                k.push('\\');
                k.push_str(&i.to_ascii_lowercase());
            }
            if let Some(p) = s.port {
                k.push_str(&format!(",{p}"));
            }
            k
        }
        Err(_) => server.trim().to_ascii_lowercase(),
    }
}

/// The credentials of `server`: the session's, else its sign-in's access token (renewed when
/// due), else the environment's.
fn credential(
    store: &SqlCredentials,
    sign_ins: &crate::signin::SignIns,
    server: &str,
) -> Result<Credential, String> {
    if let Some(c) = store.get(server) {
        return Ok(c);
    }
    if let Some(token) = sign_ins.access_token("sqlserver", &key(server)) {
        return token.map(|t| Credential::AccessToken(Password::new(t.expose())));
    }
    // a Fabric SQL endpoint without a credential of its own: the one of every Fabric SQL endpoint,
    // kept under the domain (one sign-in for all the warehouses and lakehouses)
    let fabric =
        bicraft_sqlserver::server::parse(server).is_ok_and(|s| bicraft_sqlserver::server::is_fabric(&s.host));
    if fabric && key(server) != bicraft_sqlserver::fabric::API_HOST {
        if let Some(c) = store.get(bicraft_sqlserver::fabric::DOMAIN) {
            return Ok(c);
        }
        if let Some(token) = sign_ins.access_token("sqlserver", bicraft_sqlserver::fabric::DOMAIN) {
            return token.map(|t| Credential::AccessToken(Password::new(t.expose())));
        }
    }
    if fabric {
        let to = if key(server) == bicraft_sqlserver::fabric::API_HOST {
            bicraft_sqlserver::fabric::API_HOST
        } else {
            bicraft_sqlserver::fabric::DOMAIN
        };
        return Err(format!(
            "no Microsoft Entra sign-in for Microsoft Fabric's `{server}`: sign in to {to} in Data \
             source settings (source.sign_in {{kind: sqlserver, server: {to}}}); Fabric takes no SQL \
             Server or Windows login"
        ));
    }
    // an Azure Synapse SQL endpoint without a credential of its own: the one kept under
    // sql.azuresynapse.net, which serves every workspace's endpoints (one sign-in for them all)
    if bicraft_sqlserver::server::parse(server).is_ok_and(|s| bicraft_sqlserver::server::is_synapse(&s.host))
    {
        if let Some(c) = store.get(bicraft_sqlserver::synapse::DOMAIN) {
            return Ok(c);
        }
        if let Some(token) = sign_ins.access_token("sqlserver", bicraft_sqlserver::synapse::DOMAIN) {
            return token.map(|t| Credential::AccessToken(Password::new(t.expose())));
        }
    }
    // a Dataverse environment signs in with Microsoft Entra ID only: no login to fall back on
    if bicraft_sqlserver::server::parse(server)
        .is_ok_and(|s| bicraft_sqlserver::server::is_dataverse(&s.host))
    {
        return Err(format!(
            "no Microsoft Entra sign-in for the Dataverse environment `{server}`: sign in to it in \
             Data source settings (source.sign_in {{kind: sqlserver, server}}); Dataverse takes no \
             SQL Server or Windows login"
        ));
    }
    match bicraft_env::sign_in(bicraft_sqlserver::USER_ENV, bicraft_sqlserver::PASSWORD_ENV) {
        Some((user, password)) => Ok(Credential::Sql {
            user,
            password: Password::new(&password),
        }),
        None => Err(format!(
            "no SQL Server credentials for `{server}`: enter them in Get data › SQL Server database \
             (source.credentials), or set {} and {} in the shell that runs bicraft; they are kept in \
             memory only, never stored",
            bicraft_sqlserver::USER_ENV,
            bicraft_sqlserver::PASSWORD_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<SqlServerConnector>, String> {
    crate::sandbox::require_network(s, "the SQL Server connector")?;
    let settings = match &s.sql_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.sql_credentials.clone();
    let sign_ins = s.sign_ins.clone();
    Ok(Arc::new(
        SqlServerConnector::new(
            Arc::new(move |server: &str| credential(&store, &sign_ins, server)),
            settings,
        )
        .with_pool(s.sql_pool.clone())
        .with_told(crate::call_scope::told_now()),
    ))
}

/// The Azure Synapse Analytics workspace connector of the session (`allow_connectors:
/// ["synapse"]`, docs/formats/synapse-workspace.md): Azure Resource Manager's listings, at the
/// Azure Resource Graph settings' endpoint, with the Azure Resource Graph token (both reach Azure
/// Resource Manager), and the SQL endpoints with the SQL Server connector's credentials, its
/// settings and its pool.
pub(crate) fn synapse_connector(s: &Session) -> Result<Arc<SynapseConnector>, String> {
    crate::sandbox::require_network(s, "the Azure Synapse Analytics workspace connector")?;
    let mut settings = match &s.sql_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    settings.arm_api = crate::resourcegraph::settings(s)?.endpoint;
    let store = s.sql_credentials.clone();
    let arm = s.resourcegraph_tokens.clone();
    let sign_ins = s.sign_ins.clone();
    Ok(Arc::new(
        SynapseConnector::new(
            Arc::new(move |server: &str| {
                if server == bicraft_sqlserver::synapse::ARM_HOST {
                    crate::resourcegraph::token(&arm, &sign_ins)
                        .map(|t| Credential::AccessToken(Password::new(t.text())))
                } else {
                    credential(&store, &sign_ins, server)
                }
            }),
            settings,
        )
        .with_pool(s.sql_pool.clone()),
    ))
}

/// `source.credentials`: the credentials of a SQL Server for this session.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    // without a kind, the `dsn` only Amazon Athena takes
    if opt_str(p, "kind")?.is_none() && p.get("dsn").is_some() {
        return crate::amazonathena::source_credentials(s, p);
    }
    // without a kind, a parameter only Amazon S3's access key takes
    if opt_str(p, "kind")?.is_none()
        && ["access_key_id", "secret_access_key", "session_token"]
            .iter()
            .any(|n| p.get(*n).is_some())
    {
        return crate::amazons3::source_credentials(s, p);
    }
    // without a kind, the parameter only OpenSearch's AWS sign-in takes
    if opt_str(p, "kind")?.is_none() && p.get("region").is_some() {
        return crate::opensearch::source_credentials(s, p);
    }
    // without a kind, the parameter only a Databricks workspace takes
    if opt_str(p, "kind")?.is_none() && p.get("external_links").is_some() {
        return crate::cloud_tokens::source_credentials(s, p, "databricks");
    }
    // a web source's credential: its kind, or without a kind a parameter only web sources take
    let web = match opt_str(p, "kind")? {
        Some(k) => ["web", "odata", "sharepoint"]
            .iter()
            .any(|w| k.eq_ignore_ascii_case(w)),
        None => {
            p.get("account").is_none()
                && ["url", "key", "header", "token"]
                    .iter()
                    .any(|n| p.get(*n).is_some())
        }
    };
    if web {
        return crate::source_settings::web_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("odbc")) {
        return crate::get_data::odbc_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("postgresql")) {
        return crate::postgres::source_credentials(s, p, crate::postgres::Flavor::Postgres);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("vertica")) {
        return crate::postgres::source_credentials(s, p, crate::postgres::Flavor::Vertica);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("datavirtuality")) {
        return crate::postgres::source_credentials(s, p, crate::postgres::Flavor::DataVirtuality);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("mysql")) {
        return crate::mysql::source_credentials(s, p, crate::mysql::Flavor::MySql);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("mariadb")) {
        return crate::mysql::source_credentials(s, p, crate::mysql::Flavor::MariaDb);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("db2")) {
        return crate::db2::source_credentials(s, p, crate::db2::Drda::Db2);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("informix")) {
        return crate::db2::source_credentials(s, p, crate::db2::Drda::Informix);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("clickhouse")) {
        return crate::clickhouse::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("kusto")) {
        return crate::kusto::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("analysisservices")) {
        return crate::xmla::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("atscale")) {
        return crate::xmla::atscale_source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("salesforce")) {
        return crate::salesforce::source_credentials(s, p);
    }
    // an Azure Storage credential: its kind, or without a kind the `account` only it takes
    let azure_storage = match opt_str(p, "kind")? {
        Some(k) => k.eq_ignore_ascii_case("azurestorage"),
        None => p.get("account").is_some(),
    };
    if azure_storage {
        return crate::azstorage::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("cosmosdb")) {
        return crate::cosmosdb::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("resourcegraph")) {
        return crate::resourcegraph::source_credentials(s, p);
    }
    // an Active Directory credential: its kind, or without a kind the `domain` only it takes
    let active_directory = match opt_str(p, "kind")? {
        Some(k) => k.eq_ignore_ascii_case("activedirectory"),
        None => p.get("domain").is_some(),
    };
    if active_directory {
        return crate::activedirectory::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("amazons3")) {
        return crate::amazons3::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("amazonathena")) {
        return crate::amazonathena::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("deltasharing")) {
        return crate::deltasharing::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("fhir")) {
        return crate::fhir::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("saphana")) {
        return crate::hana::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("exasol")) {
        return crate::exasol::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("netezza")) {
        return crate::netezza::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("oracle")) {
        return crate::oracle::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("bigquery")) {
        return crate::bigquery::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("googlesheets")) {
        return crate::google_sheets::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("googleanalytics")) {
        return crate::google_analytics::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("smartsheet")) {
        return crate::smartsheet::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("starburst")) {
        return crate::starburst::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("opensearch")) {
        return crate::opensearch::source_credentials(s, p);
    }
    if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case("elasticsearch")) {
        return crate::opensearch::elastic_source_credentials(s, p);
    }
    if let Some(flavor) = opt_str(p, "kind")?
        .map(str::to_ascii_lowercase)
        .as_deref()
        .and_then(crate::hive::flavor)
    {
        return crate::hive::source_credentials(s, p, flavor);
    }
    for kind in ["snowflake", "databricks"] {
        if opt_str(p, "kind")?.is_some_and(|k| k.eq_ignore_ascii_case(kind)) {
            return crate::cloud_tokens::source_credentials(s, p, kind);
        }
    }
    allow(
        p,
        &[
            "kind",
            "server",
            "authentication",
            "user",
            "password",
            "ca_file",
            "clear",
        ],
    )?;
    match opt_str(p, "kind")?.unwrap_or("sqlserver") {
        k if k.eq_ignore_ascii_case("sqlserver") => {}
        k => {
            return Err(format!(
                "unknown `kind` `{k}` (expected sqlserver, odbc, postgresql, mysql, mariadb, vertica, datavirtuality, db2, informix, saphana, clickhouse, kusto, analysisservices, atscale, azurestorage, cosmosdb, resourcegraph, activedirectory, amazons3, amazonathena, deltasharing, fhir, exasol, netezza, oracle, bigquery, googlesheets, googleanalytics, smartsheet, salesforce, starburst, opensearch, elasticsearch, spark, impala, hivellap, azurehivellap, snowflake, databricks, web, odata or sharepoint)"
            ));
        }
    }
    let server = str_param(p, "server")?;
    bicraft_sqlserver::server::parse(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.sql_credentials.clear(server);
        return Ok(json!({"kind": "sqlserver", "server": key(server), "stored": false, "cleared": cleared}));
    }
    let auth = opt_str(p, "authentication")?.unwrap_or("sql");
    let c = match auth.to_ascii_lowercase().as_str() {
        "sql" | "database" => {
            let user = str_param(p, "user")?;
            if user.trim().is_empty() || user.chars().count() > 128 {
                return Err("`user` must be a login of 1 to 128 characters".into());
            }
            let password = match p.get("password") {
                None | Some(Value::Null) => "",
                Some(Value::String(pw)) => pw.as_str(),
                Some(_) => return Err("`password` must be text".into()),
            };
            if password.chars().count() > 128 {
                return Err("`password` is longer than 128 characters".into());
            }
            Credential::Sql {
                user: user.to_string(),
                password: Password::new(password),
            }
        }
        "windows" => match opt_str(p, "user")?.map(str::trim).filter(|u| !u.is_empty()) {
            // the signed-in Windows user, through Windows' SSPI
            None => {
                if !cfg!(windows) {
                    return Err(
                        "signing in as the current Windows user needs Windows: give a domain account's \
                         `user` (DOMAIN\\user or user@domain) and `password`"
                            .into(),
                    );
                }
                if p.get("password").is_some_and(|v| !v.is_null()) {
                    return Err("`password` needs the `user` it belongs to".into());
                }
                Credential::Windows
            }
            // another account: DOMAIN\user, or user@domain (the domain then stays in the name)
            Some(name) => {
                let (domain, user) = match name.split_once('\\') {
                    Some((d, u)) => (Some(d.to_string()), u.to_string()),
                    None => (None, name.to_string()),
                };
                if user.is_empty()
                    || user.chars().count() > 256
                    || domain
                        .as_ref()
                        .is_some_and(|d| d.is_empty() || d.chars().count() > 256)
                    || name.chars().any(char::is_control)
                {
                    return Err("`user` must be DOMAIN\\user or user@domain".into());
                }
                let password = match p.get("password") {
                    None | Some(Value::Null) => "",
                    Some(Value::String(pw)) => pw.as_str(),
                    Some(_) => return Err("`password` must be text".into()),
                };
                if password.chars().count() > 256 {
                    return Err("`password` is longer than 256 characters".into());
                }
                Credential::WindowsAccount {
                    domain,
                    user,
                    password: Password::new(password),
                }
            }
        },
        other => {
            return Err(format!(
                "unknown `authentication` `{other}` (expected sql or windows)"
            ));
        }
    };
    let authentication = match c {
        Credential::Sql { .. } => "sql",
        _ => "windows",
    };
    if let Some(roots) = crate::source_settings::authority(p)? {
        let mut settings = match &s.sql_settings {
            Some(st) => st.clone(),
            None => Settings::from_env()?,
        };
        crate::source_settings::trust(&mut settings.extra_roots, roots);
        s.sql_settings = Some(settings);
    }
    s.sql_credentials.set(server, c);
    Ok(json!({"kind": "sqlserver", "server": key(server), "authentication": authentication, "stored": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        assert_eq!(key(" DB.example.com , 1500"), "db.example.com,1500");
        assert_eq!(key(r"srv\SQLExpress"), r"srv\sqlexpress");
        let c = SqlCredentials::default();
        c.set(
            "srv",
            Credential::Sql {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        );
        assert!(c.get("SRV").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("srv"));
        assert!(c.get("srv").is_none());
    }

    /// Every Fabric SQL endpoint takes the one credential kept under `fabric.microsoft.com`; the
    /// REST API does not, and neither falls back to a SQL Server login.
    #[test]
    fn fabric_endpoints_share_the_domain_credential() {
        let store = SqlCredentials::default();
        let sign_ins =
            crate::signin::SignIns::with_store(Arc::new(bicraft_auth::signin_store::MemoryStore::default()));
        let endpoint = "abc-123.datawarehouse.fabric.microsoft.com";
        let api = bicraft_sqlserver::fabric::API_HOST;
        for server in [endpoint, api] {
            let e = credential(&store, &sign_ins, server).unwrap_err();
            assert!(e.contains("Microsoft Entra") && e.contains("Fabric"), "{e}");
        }
        store.set(
            bicraft_sqlserver::fabric::DOMAIN,
            Credential::AccessToken(Password::new("eyJ.sql")),
        );
        assert!(matches!(
            credential(&store, &sign_ins, endpoint),
            Ok(Credential::AccessToken(_))
        ));
        assert!(credential(&store, &sign_ins, api).is_err());
    }
}
