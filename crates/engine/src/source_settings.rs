//! Data source settings (Power Query's *Data source settings* dialog, Microsoft Learn,
//! *Privacy levels in Power Query* and *Authentication with a data source*): the credentials of
//! web sources (`source.credentials {kind: web, url, authentication}`), held by the session in
//! memory only; the privacy level of each data source (`source.privacy`), the user's, kept by the
//! session and never in the file; the file's choice to ignore them (`source.firewall`), saved
//! with the model; and the list of the model's data sources with what is set for each
//! (`source.settings`).
//!
//! Web credentials (anonymous, basic, Web API key, bearer token) are stored for a URL prefix and
//! serve `Web.Contents`, `OData.Feed` and `SharePoint.*` (`bicraft_webdata::auth`). Privacy
//! levels (None, Public, Organizational, Private) are the user's ([`UserPrivacy`], the session's
//! `privacy`; the desktop app keeps them in its settings); a source without one may not send its
//! data to another source. The per-file option is the model's `dataAccessOptions.fastCombine`,
//! which applies only once the user confirms it in the session (`source.firewall`). Every M
//! evaluation of the model runs the privacy firewall ([`privacy_of`], `bicraft_data::privacy`).
//! See docs/formats/data-sources.md, *Privacy levels and the firewall*.

use std::collections::BTreeMap;

use bicraft_data::privacy::{Level, Privacy, SourceLevel, normalize};
use bicraft_model::SemanticModel;
use bicraft_webdata::auth::{self, Credential, Secret};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::edit::{Edit, apply};
use crate::params::{allow, opt_bool, opt_str, str_param};

/// A privacy level (Learn, *Privacy levels in Power Query*).
pub use bicraft_data::privacy::Level as PrivacyLevel;

/// Longest secret or user name accepted, in bytes.
const MAX_SECRET: usize = 16 * 1024;
/// Longest data source name accepted, in bytes.
const MAX_SOURCE: usize = 8 * 1024;
/// Largest file of certificate authorities read, in bytes.
const MAX_AUTHORITY: u64 = 4 * 1024 * 1024;
/// Most privacy levels a session keeps.
const MAX_LEVELS: usize = 1000;

/// The certificate authorities of the file `ca_file` names, for the connector to trust beside the
/// system's: a server's certificate and name stay checked.
pub(crate) fn authority(p: &Value) -> Result<Option<Vec<Vec<u8>>>, String> {
    use std::io::Read as _;
    let Some(path) = opt_str(p, "ca_file")?.map(str::trim).filter(|x| !x.is_empty()) else {
        return Ok(None);
    };
    let fail = |why: String| format!("the authority's file {path}: {why}");
    let mut text = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_AUTHORITY).read_to_end(&mut text))
        .map_err(|e| fail(bicraft_env::files::plain(&e.to_string()).into_owned()))?;
    bicraft_data::wire::tls::pem_certificates(&text)
        .map(Some)
        .map_err(fail)
}

/// Adds `more` to the authorities a connector trusts, each once.
pub(crate) fn trust(roots: &mut Vec<Vec<u8>>, more: Vec<Vec<u8>>) {
    for c in more {
        if !roots.contains(&c) {
            roots.push(c);
        }
    }
}

/// The user's privacy settings in a session (`Session::privacy`): never read from or saved with a
/// file. The desktop app keeps the levels in its settings and sets them again in each session.
#[derive(Debug, Clone, Default)]
pub struct UserPrivacy {
    /// The levels the user set (`source.privacy`), in the order set.
    pub levels: Vec<SourceLevel>,
    /// The user confirmed in this session that the open file's option to ignore the privacy
    /// levels applies (`source.firewall {ignore_privacy_levels: true}`); opening a file or
    /// starting a new model forgets it.
    pub ignore_confirmed: bool,
}

/// Whether the file asks to ignore the privacy levels (Power BI's per-file option, the model's
/// `dataAccessOptions.fastCombine`).
pub(crate) fn file_ignores_levels(m: &SemanticModel) -> bool {
    m.extra
        .get("dataAccessOptions")
        .and_then(|o| o.get("fastCombine"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Whether the levels are ignored: the file asks and the user confirmed it.
pub(crate) fn ignores_levels(m: Option<&SemanticModel>, user: &UserPrivacy) -> bool {
    user.ignore_confirmed && m.is_some_and(file_ignores_levels)
}

/// The privacy firewall's options for evaluating the query `query` of `m`: the user's levels,
/// enforced unless the user confirmed the file's option to ignore them.
pub(crate) fn privacy_of(m: Option<&SemanticModel>, user: &UserPrivacy, query: &str) -> Privacy {
    Privacy {
        enforce: !ignores_levels(m, user),
        levels: user.levels.clone(),
        query: query.to_string(),
    }
}

/// Forgets the confirmation of a file's option to ignore the levels (a file is opened, a new model
/// started).
pub(crate) fn forget_confirmation(s: &mut Session) {
    s.privacy.ignore_confirmed = false;
}

/// The kinds a privacy level is kept under (`source.privacy`'s `kind`): every kind a data
/// source's level can be set for. `odata` and `sharepoint` are `web`, `folder` is `file`.
pub const PRIVACY_KINDS: [&str; 42] = [
    "web",
    "sqlserver",
    "postgresql",
    "mysql",
    "mariadb",
    "vertica",
    "datavirtuality",
    "db2",
    "informix",
    "saphana",
    "clickhouse",
    "kusto",
    "analysisservices",
    "atscale",
    "azurestorage",
    "cosmosdb",
    "resourcegraph",
    "costmanagement",
    "synapse",
    "activedirectory",
    "amazons3",
    "amazonathena",
    "deltasharing",
    "fhir",
    "exasol",
    "netezza",
    "oracle",
    "bigquery",
    "googlesheets",
    "googleanalytics",
    "smartsheet",
    "salesforce",
    "starburst",
    "opensearch",
    "elasticsearch",
    "spark",
    "impala",
    "hivellap",
    "azurehivellap",
    "snowflake",
    "databricks",
    "file",
];

fn kind_param(p: &Value) -> Result<&'static str, String> {
    let Some(kind) = opt_str(p, "kind")? else {
        return Ok("web");
    };
    let kind = kind.to_ascii_lowercase();
    match kind.as_str() {
        "odata" | "sharepoint" => return Ok("web"),
        "folder" => return Ok("file"),
        _ => {}
    }
    PRIVACY_KINDS.iter().copied().find(|k| *k == kind).ok_or_else(|| {
        format!(
            "unknown `kind` `{kind}` (expected one of {})",
            PRIVACY_KINDS.join(", ")
        )
    })
}

fn secret<'a>(p: &'a Value, key: &str) -> Result<&'a str, String> {
    let v = match p.get(key) {
        None | Some(Value::Null) => "",
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err(format!("`{key}` must be text")),
    };
    if v.len() > MAX_SECRET || v.chars().any(|c| c == '\r' || c == '\n' || c == '\0') {
        return Err(format!(
            "`{key}` is longer than {MAX_SECRET} bytes or holds a line break"
        ));
    }
    Ok(v)
}

/// The checked URL of a web source.
fn web_url(p: &Value) -> Result<String, String> {
    let url = str_param(p, "url")?.trim();
    bicraft_webdata::http::check_url(url).map_err(|e| e.message)?;
    if url.len() > MAX_SOURCE {
        return Err(format!("`url` is longer than {MAX_SOURCE} bytes"));
    }
    Ok(url.to_string())
}

/// `source.credentials {kind: web | odata | sharepoint, url, authentication, …}`.
pub(crate) fn web_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "kind",
            "url",
            "authentication",
            "user",
            "password",
            "key",
            "header",
            "token",
            "clear",
        ],
    )?;
    let url = web_url(p)?;
    let prefix = auth::normalize(&url);
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.web_credentials.clear(&url);
        return Ok(json!({"kind": "web", "url": prefix, "stored": false, "cleared": cleared}));
    }
    let method = opt_str(p, "authentication")?
        .unwrap_or("anonymous")
        .to_ascii_lowercase();
    let c = match method.as_str() {
        "anonymous" => Credential::Anonymous,
        "basic" | "windows" => {
            let basic = method == "basic";
            let user = opt_str(p, "user")?.unwrap_or_default();
            if user.is_empty() && !basic {
                return Err(
                    "a web source is signed in on with a Windows account's name and password: give `user` \
                     (DOMAIN\\user or user@domain) and `password`"
                        .into(),
                );
            }
            if user.is_empty()
                || user.len() > 1024
                || (basic && user.contains(':'))
                || user.chars().any(char::is_control)
            {
                return Err("`user` must be a user name of 1 to 1024 bytes, without `:`".into());
            }
            let (user, password) = (user.to_string(), Secret::new(secret(p, "password")?));
            match basic {
                true => Credential::Basic { user, password },
                false => Credential::Windows { user, password },
            }
        }
        "key" => {
            let key = secret(p, "key")?;
            if key.is_empty() {
                return Err("a Web API key credential needs `key`".into());
            }
            let header = match opt_str(p, "header")?.map(str::trim) {
                None | Some("") => None,
                Some(h) => {
                    bicraft_webdata::http::check_headers(&[(h.to_string(), String::new())])
                        .map_err(|e| e.message)?;
                    if h.eq_ignore_ascii_case("cookie") {
                        return Err("the key's `header` cannot be Cookie".into());
                    }
                    Some(h.to_string())
                }
            };
            Credential::Key {
                key: Secret::new(key),
                header,
            }
        }
        "bearer" | "organizational" => {
            let token = secret(p, "token")?.trim();
            if token.is_empty() {
                return Err("a bearer credential needs `token` (an access token obtained elsewhere)".into());
            }
            Credential::Bearer {
                token: Secret::new(token),
            }
        }
        other => {
            return Err(format!(
                "unknown `authentication` `{other}` (expected anonymous, basic, windows, key or bearer)"
            ));
        }
    };
    let kind = c.kind();
    if !s.web_credentials.set(&url, c) {
        return Err(format!(
            "this session already holds {} web credentials",
            auth::MAX_STORED
        ));
    }
    Ok(json!({"kind": "web", "url": prefix, "authentication": kind, "stored": true}))
}

/// `source.privacy`: the privacy level of a data source, the user's: kept by the session, never
/// in the file.
pub(crate) fn source_privacy(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "source", "level", "clear"])?;
    let kind = kind_param(p)?;
    let source = str_param(p, "source")?;
    if source.trim().is_empty() || source.len() > MAX_SOURCE || source.contains('\0') {
        return Err(format!(
            "`source` must name a data source of at most {MAX_SOURCE} bytes"
        ));
    }
    if kind == "web" {
        bicraft_webdata::http::check_url(source.trim()).map_err(|e| e.message)?;
    }
    if kind == "googlesheets" {
        bicraft_webdata::google_sheets::spreadsheet_id(source).map_err(|e| e.message)?;
    }
    let key = normalize(kind, source);
    let clear = opt_bool(p, "clear")?.unwrap_or(false);
    let level = if clear {
        None
    } else {
        let text = str_param(p, "level")?;
        Some(Level::parse(text).ok_or_else(|| {
            format!("unknown `level` `{text}` (expected none, public, organizational or private)")
        })?)
    };
    let all = &mut s.privacy.levels;
    let at = all.iter().position(|l| l.kind == kind && l.source == key);
    let mut r = Map::new();
    r.insert("kind".into(), json!(kind));
    r.insert("source".into(), json!(key));
    match (level, at) {
        (None, at) => {
            if let Some(i) = at {
                all.remove(i);
            }
            r.insert("level".into(), Value::Null);
            r.insert("cleared".into(), json!(at.is_some()));
        }
        (Some(level), Some(i)) => {
            if let Some(l) = all.get_mut(i) {
                l.level = level;
            }
            r.insert("level".into(), json!(level.name()));
        }
        (Some(level), None) => {
            if all.len() >= MAX_LEVELS {
                return Err(format!("this session already keeps {MAX_LEVELS} privacy levels"));
            }
            all.push(SourceLevel {
                kind: kind.to_string(),
                source: key.clone(),
                level,
            });
            r.insert("level".into(), json!(level.name()));
        }
    }
    r.insert(
        "firewall".into(),
        json!(!ignores_levels(s.model.as_ref(), &s.privacy)),
    );
    Ok(Value::Object(r))
}

/// `source.firewall {ignore_privacy_levels}`: Power BI's per-file option *Ignore the Privacy
/// Levels*, the model's `dataAccessOptions.fastCombine` (one undo step). Running it is the user's
/// confirmation: true also lets the option apply in this session, false withdraws it.
pub(crate) fn source_firewall(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["ignore_privacy_levels"])?;
    let ignore = opt_bool(p, "ignore_privacy_levels")?
        .ok_or("source.firewall needs `ignore_privacy_levels` (true or false)")?;
    crate::commands::model(s)?;
    let levels = s.privacy.levels.len();
    let r = apply(s, &Value::Null, |m| {
        let options = m
            .extra
            .entry("dataAccessOptions")
            .or_insert_with(|| Value::Object(Map::new()));
        if !options.is_object() {
            *options = Value::Object(Map::new());
        }
        if let Some(o) = options.as_object_mut() {
            if ignore {
                o.insert("fastCombine".into(), Value::Bool(true));
            } else {
                o.remove("fastCombine");
            }
        }
        Ok(Edit::new(json!({
            "ignore_privacy_levels": ignore,
            "firewall": !ignore,
            "levels": levels,
        })))
    })?;
    s.privacy.ignore_confirmed = ignore;
    Ok(r)
}

/// The kind and name of a data source an argument of `function` names.
fn source_of(function: &str, role: &str, value: &str) -> Option<(&'static str, String)> {
    match role {
        // Azure Blob Storage and Data Lake: the account, whether named or in a URL
        "url" | "account" if bicraft_azstorage::FUNCTIONS.contains(&function) => {
            Some(("azurestorage", value.to_string()))
        }
        // a spreadsheet is its own source, as its URL names it (Microsoft Learn, *Google Sheets*)
        "url" if function == bicraft_webdata::google_sheets::FUNCTION => {
            Some(("googlesheets", value.to_string()))
        }
        // Amazon S3: the bucket's (or folder's) URL
        "url" if function == bicraft_amazons3::FUNCTION => Some(("amazons3", value.to_string())),
        // Delta Sharing: the sharing server's URL
        "url" if function == bicraft_opensearch::elastic::FUNCTION => {
            Some(("elasticsearch", value.to_string()))
        }
        "url" if function == bicraft_deltasharing::FUNCTION => Some(("deltasharing", value.to_string())),
        // FHIR: the server's base URL
        "url" if function == bicraft_fhir::FUNCTION => Some(("fhir", value.to_string())),
        // Azure Cosmos DB: the account's endpoint
        "url" if function == "DocumentDB.Contents" || function == "CosmosDB.Contents" => {
            Some(("cosmosdb", value.to_string()))
        }
        // a Salesforce org: its login URL
        "url" if function.starts_with("Salesforce.") => Some(("salesforce", value.to_string())),
        "url" => Some(("web", value.to_string())),
        "server" if function.starts_with("Sql.") || function == "CommonDataService.Database" => {
            Some(("sqlserver", value.to_string()))
        }
        "server"
            if function.starts_with("PostgreSQL.")
                || function == "AzurePostgreSQL.Database"
                || function == "AmazonRedshift.Database"
                || function == "AzureHorizonDB.Database" =>
        {
            Some(("postgresql", value.to_string()))
        }
        "server"
            if function.starts_with("MySQL.")
                || function == "AzureDatabaseForMySQL.Database"
                || function == "SingleStoreODBC.Contents" =>
        {
            Some(("mysql", value.to_string()))
        }
        "server" if function == "MariaDB.Contents" => Some(("mariadb", value.to_string())),
        "server" if function == "Vertica.Database" => Some(("vertica", value.to_string())),
        "server" if function == bicraft_postgres::DATAVIRTUALITY_FUNCTION => {
            Some(("datavirtuality", value.to_string()))
        }
        "server" if function.starts_with("DB2.") => Some(("db2", value.to_string())),
        "server" if function.starts_with("Informix.") => Some(("informix", value.to_string())),
        "server" if function.starts_with("SapHana.") => Some(("saphana", value.to_string())),
        "server" if function == "ClickHouse.Database" => Some(("clickhouse", value.to_string())),
        "server" if function.starts_with("AzureDataExplorer.") || function.starts_with("Kusto.") => {
            Some(("kusto", value.to_string()))
        }
        "server" if function.starts_with("AnalysisServices.") => {
            Some(("analysisservices", value.to_string()))
        }
        "server" if function == bicraft_xmla::ATSCALE_FUNCTION => Some(("atscale", value.to_string())),
        "server" if function == "Exasol.Database" => Some(("exasol", value.to_string())),
        // an Active Directory forest: the domain the query names
        "server" if function == bicraft_ldap::FUNCTION => Some(("activedirectory", value.to_string())),
        "server" if function == "Netezza.Database" => Some(("netezza", value.to_string())),
        "server" if function == "Oracle.Database" => Some(("oracle", value.to_string())),
        // Amazon Athena: the ODBC data source name
        "server" if function == bicraft_athena::FUNCTION => Some(("amazonathena", value.to_string())),
        "server" if function == "StarburstPresto.Contents" || function == "StarburstAad.Contents" => {
            Some(("starburst", value.to_string()))
        }
        // an OpenSearch cluster: its host (the port and UseSSL are arguments of their own)
        "server"
            if function == bicraft_opensearch::FUNCTION
                || function == bicraft_opensearch::AMAZON_FUNCTION =>
        {
            Some(("opensearch", bicraft_opensearch::key(value)))
        }
        "server" if function == "ApacheSpark.Tables" => Some(("spark", value.to_string())),
        "server" if function == "Impala.Database" => Some(("impala", value.to_string())),
        "server" if function == "ApacheHiveLLAP.Database" => Some(("hivellap", value.to_string())),
        "server" if function == "AzureHiveLLAP.Database" => Some(("azurehivellap", value.to_string())),
        "server" if function.starts_with("Snowflake.") => Some(("snowflake", value.to_string())),
        "host" if function.starts_with("Databricks") => Some(("databricks", value.to_string())),
        "path" | "folder" => Some(("file", value.to_string())),
        // an ODBC connection to a SQLite or DuckDB file is that file (BIcraft reads it as one); one whose
        // driver BIcraft stands in for is the mapped connector's server, signed in to as that
        // connector (docs/formats/odbc.md)
        "connection_string" if function.starts_with("Odbc.") => {
            match bicraft_data::m::sources::odbc_file(value) {
                Some(f) => Some(("file", f.path)),
                None => bicraft_data::m::odbc_drivers::target_of(value).map(|t| (t.kind, t.server)),
            }
        }
        // an OLE DB connection is its provider's: the mapped connector's server, an Access file,
        // an Analysis Services endpoint (docs/formats/oledb.md)
        "connection_string" if function.starts_with("OleDb.") => {
            bicraft_data::m::oledb_providers::source_of(value)
        }
        _ => None,
    }
}

/// `source.settings`: the model's data sources (literal arguments of its source functions) and
/// the stored web credentials, each with its credential kind (never the secret) and privacy
/// level.
pub(crate) fn source_settings(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    // (kind, normalized) -> (shown, functions)
    let mut found: BTreeMap<(String, String), (String, Vec<String>)> = BTreeMap::new();
    if s.model.is_some() {
        let listed = crate::sources::sources_list(s, &json!({}))?;
        for src in listed
            .get("sources")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let function = src.get("function").and_then(Value::as_str).unwrap_or("");
            // Business Central's calls name no URL: the API's root is the web source
            if function == bicraft_webdata::dynamics::BUSINESS_CENTRAL {
                let shown = bicraft_data::m::sources::BUSINESS_CENTRAL.to_string();
                let e = found
                    .entry(("web".to_string(), normalize("web", &shown)))
                    .or_insert_with(|| (shown, Vec::new()));
                if !e.1.iter().any(|f| f == function) {
                    e.1.push(function.to_string());
                }
            }
            // Outlook Calendar's calls name no URL: Microsoft Graph is the web source
            if function == bicraft_webdata::outlook::FUNCTION {
                let shown = bicraft_data::m::sources::MICROSOFT_GRAPH.to_string();
                let e = found
                    .entry(("web".to_string(), normalize("web", &shown)))
                    .or_insert_with(|| (shown, Vec::new()));
                if !e.1.iter().any(|f| f == function) {
                    e.1.push(function.to_string());
                }
            }
            // `GoogleBigQuery.Database` names no server: the session's one BigQuery source (and
            // `GoogleBigQueryAad.Database` its one Microsoft Entra source)
            if function == bicraft_bigquery::FUNCTION || function == bicraft_bigquery::FUNCTION_AAD {
                let shown = if function == bicraft_bigquery::FUNCTION {
                    bicraft_bigquery::SOURCE
                } else {
                    bicraft_bigquery::SOURCE_AAD
                }
                .to_string();
                let e = found
                    .entry(("bigquery".to_string(), normalize("bigquery", &shown)))
                    .or_insert_with(|| (shown, Vec::new()));
                if e.1.is_empty() {
                    e.1.push(function.to_string());
                }
            }
            // `AzureResourceGraph.Query` names no server: the session's one Resource Graph source
            if function == bicraft_resourcegraph::FUNCTION {
                let shown = bicraft_resourcegraph::SOURCE.to_string();
                let e = found
                    .entry(("resourcegraph".to_string(), crate::resourcegraph::key()))
                    .or_insert_with(|| (shown, Vec::new()));
                if e.1.is_empty() {
                    e.1.push(function.to_string());
                }
            }
            // `AzureCostManagement.Tables` names no server: the session's one Cost Management source
            if function == bicraft_resourcegraph::cost::FUNCTION {
                let e = found
                    .entry(("costmanagement".to_string(), crate::resourcegraph::cost_key()))
                    .or_insert_with(|| (bicraft_resourcegraph::cost::SOURCE.to_string(), Vec::new()));
                if e.1.is_empty() {
                    e.1.push(function.to_string());
                }
            }
            // `Synapse.Contents` names no server: the session's one Azure Synapse Analytics
            // workspace source (the workspaces Azure Resource Manager lists)
            if function == bicraft_sqlserver::synapse::FUNCTION {
                let shown = bicraft_data::m::sources::SYNAPSE.to_string();
                let e = found
                    .entry(("synapse".to_string(), normalize("synapse", &shown)))
                    .or_insert_with(|| (shown, Vec::new()));
                if e.1.is_empty() {
                    e.1.push(function.to_string());
                }
            }
            // the Fabric entries name no server: the Fabric REST API lists the workspaces they
            // reach
            if [
                bicraft_sqlserver::fabric::WAREHOUSE,
                bicraft_sqlserver::fabric::LAKEHOUSE,
                bicraft_sqlserver::fabric::FABRIC_SQL,
                bicraft_sqlserver::fabric::SQL_ANALYTICS,
            ]
            .contains(&function)
            {
                let shown = bicraft_data::m::sources::FABRIC_API.to_string();
                let e = found
                    .entry(("sqlserver".to_string(), normalize("sqlserver", &shown)))
                    .or_insert_with(|| (shown, Vec::new()));
                if !e.1.iter().any(|f| f == function) {
                    e.1.push(function.to_string());
                }
            }
            // `OneLake.Contents` names a path: OneLake's Data Lake Storage endpoint, an Azure Storage
            // source (the account `onelake`)
            if function == bicraft_azstorage::ONELAKE_FUNCTION {
                let shown = bicraft_data::m::sources::ONELAKE.to_string();
                let e = found
                    .entry(("azurestorage".to_string(), normalize("azurestorage", &shown)))
                    .or_insert_with(|| (shown, Vec::new()));
                if !e.1.iter().any(|f| f == function) {
                    e.1.push(function.to_string());
                }
            }
            // `GoogleAnalytics.Accounts` names no account: the session's one Google Analytics source
            if function == bicraft_webdata::google_analytics::FUNCTION {
                let shown = bicraft_webdata::google_analytics::SOURCE.to_string();
                let e = found
                    .entry((
                        "googleanalytics".to_string(),
                        normalize("googleanalytics", &shown),
                    ))
                    .or_insert_with(|| (shown, Vec::new()));
                if e.1.is_empty() {
                    e.1.push(function.to_string());
                }
            }
            // `SmartsheetGlobal.Contents` names a region: the session's one Smartsheet source
            if function == bicraft_webdata::smartsheet::FUNCTION {
                let shown = bicraft_webdata::smartsheet::SOURCE.to_string();
                let e = found
                    .entry(("smartsheet".to_string(), normalize("smartsheet", &shown)))
                    .or_insert_with(|| (shown, Vec::new()));
                if e.1.is_empty() {
                    e.1.push(function.to_string());
                }
            }
            // a Salesforce call without a login URL reaches production's
            let has_url = src.get("arguments").and_then(Value::as_array).is_some_and(|a| {
                a.iter()
                    .any(|x| x.get("role").and_then(Value::as_str) == Some("url"))
            });
            // `AmazonS3.Storage` without a URL: the buckets of the access key, one source
            if function == bicraft_amazons3::FUNCTION && !has_url {
                let shown = bicraft_amazons3::SOURCE.to_string();
                let e = found
                    .entry(("amazons3".to_string(), normalize("amazons3", &shown)))
                    .or_insert_with(|| (shown, Vec::new()));
                if e.1.is_empty() {
                    e.1.push(function.to_string());
                }
            }
            if function.starts_with("Salesforce.") && !has_url {
                let shown = bicraft_salesforce::DEFAULT_LOGIN.to_string();
                let e = found
                    .entry(("salesforce".to_string(), normalize("salesforce", &shown)))
                    .or_insert_with(|| (shown, Vec::new()));
                if !e.1.iter().any(|f| f == function) {
                    e.1.push(function.to_string());
                }
            }
            for a in src
                .get("arguments")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let (Some(role), Some(value)) = (
                    a.get("role").and_then(Value::as_str),
                    a.get("value").and_then(Value::as_str),
                ) else {
                    continue;
                };
                if let Some((kind, shown)) = source_of(function, role, value) {
                    let e = found
                        .entry((kind.to_string(), normalize(kind, &shown)))
                        .or_insert_with(|| (shown, Vec::new()));
                    if !e.1.iter().any(|f| f == function) {
                        e.1.push(function.to_string());
                    }
                }
            }
        }
    }
    // what a credential was entered for in this session, its queries not loaded yet
    for (kind, sources) in [
        ("azurestorage", s.azstorage_credentials.sources()),
        ("amazons3", s.amazons3_credentials.sources()),
        ("amazonathena", s.amazonathena_credentials.sources()),
        ("deltasharing", s.deltasharing_tokens.sources()),
        ("fhir", s.fhir_tokens.sources()),
        ("opensearch", s.opensearch_credentials.sources()),
        ("elasticsearch", s.elasticsearch_credentials.sources()),
        ("analysisservices", s.xmla_credentials.sources()),
        ("atscale", s.atscale_credentials.sources()),
    ] {
        for source in sources {
            found
                .entry((kind.to_string(), normalize(kind, &source)))
                .or_insert_with(|| (source, Vec::new()));
        }
    }
    for (prefix, _) in s.web_credentials.list() {
        found
            .entry(("web".to_string(), auth::normalize(&prefix)))
            .or_insert_with(|| (prefix.clone(), Vec::new()));
    }
    for (kind, host) in s.cloud_tokens.list() {
        found
            .entry((kind.to_string(), normalize(kind, &host)))
            .or_insert_with(|| (host, Vec::new()));
    }
    if s.bigquery_credentials.google.has() {
        let shown = bicraft_bigquery::SOURCE.to_string();
        found
            .entry(("bigquery".to_string(), normalize("bigquery", &shown)))
            .or_insert_with(|| (shown, Vec::new()));
    }
    if s.bigquery_credentials.entra.has() {
        found
            .entry(("bigquery".to_string(), crate::bigquery::aad_key()))
            .or_insert_with(|| (bicraft_bigquery::SOURCE_AAD.to_string(), Vec::new()));
    }
    if s.resourcegraph_tokens.has() {
        found
            .entry(("resourcegraph".to_string(), crate::resourcegraph::key()))
            .or_insert_with(|| (bicraft_resourcegraph::SOURCE.to_string(), Vec::new()));
    }
    if s.google_analytics_credentials.has() {
        let shown = bicraft_webdata::google_analytics::SOURCE.to_string();
        found
            .entry((
                "googleanalytics".to_string(),
                normalize("googleanalytics", &shown),
            ))
            .or_insert_with(|| (shown, Vec::new()));
    }
    if s.smartsheet_credentials.has() {
        let shown = bicraft_webdata::smartsheet::SOURCE.to_string();
        found
            .entry(("smartsheet".to_string(), normalize("smartsheet", &shown)))
            .or_insert_with(|| (shown, Vec::new()));
    }
    for (kind, name) in s.sign_ins.sources() {
        found
            .entry((kind, name.clone()))
            .or_insert_with(|| (name, Vec::new()));
    }
    let privacy = privacy_of(s.model.as_ref(), &s.privacy, "");
    let file_ignores = s.model.as_ref().is_some_and(file_ignores_levels);
    for l in &privacy.levels {
        found
            .entry((l.kind.clone(), l.source.clone()))
            .or_insert_with(|| (l.source.clone(), Vec::new()));
    }
    let sources: Vec<Value> = found
        .into_iter()
        .map(|((kind, key), (shown, functions))| {
            let stored = match kind.as_str() {
                "web" => s.web_credentials.get(&shown).map(|c| c.kind()),
                "sqlserver" => s.sql_credentials.get(&shown).map(|c| match c {
                    bicraft_sqlserver::Credential::Sql { .. } => "database",
                    bicraft_sqlserver::Credential::AccessToken(_) => "organizational",
                    _ => "windows",
                }),
                "postgresql" => s.pg_credentials.get(&shown).map(|_| "database"),
                "mysql" => s.mysql_credentials.get(&shown).map(|_| "database"),
                "mariadb" => s.mariadb_credentials.get(&shown).map(|_| "database"),
                "vertica" => s.vertica_credentials.get(&shown).map(|_| "database"),
                "datavirtuality" => s.datavirtuality_credentials.get(&shown).map(|_| "database"),
                "db2" => s.db2_credentials.get(&shown).map(|_| "database"),
                "informix" => s.informix_credentials.get(&shown).map(|_| "database"),
                "saphana" => s.hana_credentials.get(&shown).map(|_| "database"),
                "clickhouse" => s.clickhouse_credentials.get(&shown).map(|_| "database"),
                "kusto" => s.kusto_tokens.get(&shown).map(|_| "token"),
                "analysisservices" => s.xmla_credentials.get(&shown).map(|c| c.kind()),
                "atscale" => s.atscale_credentials.get(&shown).map(|c| c.kind()),
                "azurestorage" => s.azstorage_credentials.get(&shown).map(|c| c.kind()),
                "cosmosdb" => s.cosmosdb_credentials.get(&shown).map(|_| "key"),
                "activedirectory" => s.activedirectory_credentials.get(&shown).map(|_| "alternate"),
                "resourcegraph" => s.resourcegraph_tokens.has().then_some("token"),
                // Resource Graph's token (both reach Azure Resource Manager)
                "costmanagement" => s.resourcegraph_tokens.has().then_some("token"),
                // its listings' token is Resource Graph's (both reach Azure Resource Manager)
                "synapse" => s.resourcegraph_tokens.has().then_some("token"),
                "amazons3" => s
                    .amazons3_credentials
                    .get(&bicraft_amazons3::key(Some(&shown)))
                    .map(|_| "key"),
                "amazonathena" => s
                    .amazonathena_credentials
                    .get(&bicraft_athena::key(&shown))
                    .map(|_| "key"),
                "deltasharing" => s
                    .deltasharing_tokens
                    .get(&bicraft_deltasharing::key(&shown))
                    .map(|_| "token"),
                "fhir" => s.fhir_tokens.get(&bicraft_fhir::key(&shown)).map(|_| "token"),
                "exasol" => s.exasol_credentials.get(&shown).map(|_| "database"),
                "netezza" => s.netezza_credentials.get(&shown).map(|_| "database"),
                "oracle" => s.oracle_credentials.get(&shown).map(|_| "database"),
                "bigquery" if key == crate::bigquery::aad_key() => {
                    s.bigquery_credentials.entra.has().then_some("token")
                }
                "bigquery" => s.bigquery_credentials.google.has().then_some("token"),
                "googlesheets" => s.google_sheets_credentials.has().then_some("token"),
                "googleanalytics" => s.google_analytics_credentials.has().then_some("token"),
                "smartsheet" => s.smartsheet_credentials.has().then_some("token"),
                "salesforce" => s.salesforce_tokens.get(&shown).map(|_| "token"),
                "starburst" => s.starburst_credentials.get(&shown).map(|c| c.kind()),
                "opensearch" => s.opensearch_credentials.get(&shown).map(|c| c.kind()),
                "elasticsearch" => s.elasticsearch_credentials.get(&shown).map(|c| c.kind()),
                "spark" | "impala" | "hivellap" | "azurehivellap" => crate::hive::flavor(&kind)
                    .and_then(|f| s.hive_credentials.get(&crate::hive::slot(f, &shown)))
                    .map(|c| if c.is_some() { "database" } else { "anonymous" }),
                "snowflake" | "databricks" => s.cloud_tokens.has(&kind, &shown).then_some("token"),
                _ => None,
            };
            // a web source's sign-in is kept for its exact prefix here
            let sign_in = match kind.as_str() {
                "web" | "sqlserver" if stored.is_none() => s.sign_ins.status(&kind, &key),
                "kusto" if stored.is_none() => s.sign_ins.status(&kind, &bicraft_kusto::key(&shown)),
                "analysisservices" if stored.is_none() => {
                    s.sign_ins.status(&kind, &bicraft_xmla::key(&shown))
                }
                "salesforce" if stored.is_none() => {
                    s.sign_ins.status(&kind, &bicraft_salesforce::key(&shown))
                }
                "resourcegraph" if stored.is_none() => s.sign_ins.status(&kind, &key),
                "costmanagement" | "synapse" if stored.is_none() => {
                    s.sign_ins.status("resourcegraph", &crate::resourcegraph::key())
                }
                // only `GoogleBigQueryAad` signs in (Microsoft Entra ID)
                "bigquery" if stored.is_none() => s.sign_ins.status(&kind, &key),
                "starburst" if stored.is_none() => s.sign_ins.status(&kind, &bicraft_trino::key(&shown)),
                "fhir" if stored.is_none() => s.sign_ins.status(&kind, &bicraft_fhir::key(&shown)),
                "azurestorage" if stored.is_none() => {
                    s.sign_ins.status(&kind, &bicraft_azstorage::key(&shown))
                }
                _ => None,
            };
            let credential = stored.or(sign_in.as_ref().map(|_| "organizational"));
            // its own level, and the one that applies: its own, else that of a folder or URL above it
            let (from, applies) = privacy.level_of(&kind, &key);
            let own = applies.filter(|_| from == key);
            let mut v = json!({
                "kind": kind,
                "source": shown,
                "key": key,
                "functions": functions,
                "credential": credential,
                "privacy": own.map(Level::name),
                "applies": applies.map(Level::name),
                "applies_from": applies.and((from != key).then_some(from)),
            });
            if let Some(si) = sign_in {
                v["sign_in"] = si;
            }
            if kind == "databricks" {
                let own = s.cloud_tokens.links(&shown);
                v["external_links"] = json!(own.unwrap_or_else(|| crate::cloud_tokens::links_by_default(s)));
            }
            v
        })
        .collect();
    let mut out = json!({
        "sources": sources,
        "firewall": privacy.enforce,
        "ignore_privacy_levels": !privacy.enforce,
        "file_ignores_privacy_levels": file_ignores,
    });
    if file_ignores && privacy.enforce {
        out["note"] = json!(
            "This file asks to ignore the privacy levels. They are still enforced: run source.firewall \
             {ignore_privacy_levels: true} (Options, Privacy) to confirm it for this session."
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_kinds_are_taken_as_named_and_others_refused() {
        for kind in PRIVACY_KINDS {
            assert_eq!(kind_param(&json!({"kind": kind})), Ok(kind));
        }
        assert_eq!(kind_param(&json!({"kind": "OData"})), Ok("web"));
        assert_eq!(kind_param(&json!({"kind": "folder"})), Ok("file"));
        assert_eq!(kind_param(&json!({})), Ok("web"));
        let e = kind_param(&json!({"kind": "nope"})).unwrap_err();
        assert!(e.contains("opensearch"), "{e}");
    }

    /// A server whose certificate a company signed: its authority's file is read with the login, for
    /// that connector alone; a file that holds no certificate is refused and stores no login.
    #[test]
    fn an_authority_is_trusted_by_its_connector_only() {
        let ca = concat!(env!("CARGO_MANIFEST_DIR"), "/../postgres/testdata/ca.pem");
        for kind in ["postgresql", "mysql", "mariadb", "sqlserver"] {
            let mut s = Session::new();
            let server = if kind == "informix" {
                "db.example.com:9089"
            } else {
                "db.example.com"
            };
            let login = |ca: &str| json!({"kind": kind, "server": server, "user": "u", "password": "p", "ca_file": ca});
            for bad in [
                concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
                "no/such/file.pem",
            ] {
                let e = s.execute("source.credentials", &login(bad)).unwrap_err();
                assert!(e.contains("authority"), "{kind}: {e}");
            }
            let trusted = |s: &Session| {
                [
                    s.pg_settings.as_ref().map_or(0, |x| x.extra_roots.len()),
                    s.mysql_settings.as_ref().map_or(0, |x| x.extra_roots.len()),
                    s.sql_settings.as_ref().map_or(0, |x| x.extra_roots.len()),
                ]
            };
            assert_eq!(trusted(&s), [0, 0, 0], "{kind}");
            for _ in 0..2 {
                s.execute("source.credentials", &login(ca)).unwrap();
            }
            let want = match kind {
                "postgresql" => [1, 0, 0],
                "sqlserver" => [0, 0, 1],
                _ => [0, 1, 0],
            };
            assert_eq!(trusted(&s), want, "{kind}");
        }
    }

    /// Every database signed in to with a user name and its password takes its authority's file (G1331): a file without
    /// a certificate is refused and no login is kept, one that has one is trusted once, whatever the connector.
    #[test]
    fn every_database_takes_its_authoritys_file() {
        let ca = concat!(env!("CARGO_MANIFEST_DIR"), "/../postgres/testdata/ca.pem");
        let count = |s: &Session| {
            let of = [
                s.pg_settings.as_ref().map(|x| x.extra_roots.len()),
                s.db2_settings.as_ref().map(|x| x.extra_roots.len()),
                s.hana_settings.as_ref().map(|x| x.extra_roots.len()),
                s.clickhouse_settings.as_ref().map(|x| x.extra_roots.len()),
                s.exasol_settings.as_ref().map(|x| x.extra_roots.len()),
                s.oracle_settings.as_ref().map(|x| x.extra_roots.len()),
                s.starburst_settings.as_ref().map(|x| x.extra_roots.len()),
                Some(s.hive_authorities.len()),
            ];
            of.into_iter().flatten().sum::<usize>()
        };
        for kind in [
            "vertica",
            "datavirtuality",
            "netezza",
            "db2",
            "informix",
            "saphana",
            "clickhouse",
            "exasol",
            "oracle",
            "starburst",
            "spark",
            "impala",
            "hivellap",
            "azurehivellap",
        ] {
            let mut s = Session::new();
            let server = if kind == "informix" {
                "db.example.com:9089"
            } else {
                "db.example.com"
            };
            let login = |ca: &str| json!({"kind": kind, "server": server, "user": "u", "password": "p", "ca_file": ca});
            let bad = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
            let e = s.execute("source.credentials", &login(bad)).unwrap_err();
            assert!(e.contains("authority's file"), "{kind}: {e}");
            assert_eq!(count(&s), 0, "{kind}");
            for _ in 0..2 {
                s.execute("source.credentials", &login(ca))
                    .unwrap_or_else(|e| panic!("{kind}: {e}"));
            }
            assert_eq!(count(&s), 1, "{kind}");
        }
    }

    #[test]
    fn credentials_privacy_and_listing() {
        let mut s = Session::new();
        let fails = |s: &mut Session, f: fn(&mut Session, &Value) -> Result<Value, String>, p: Value| {
            assert!(f(s, &p).is_err(), "{p}");
        };
        for p in [
            json!({"kind": "web"}),
            json!({"kind": "web", "url": "ftp://x/y"}),
            json!({"kind": "web", "url": "https://h/", "authentication": "basic"}),
            json!({"kind": "web", "url": "https://h/", "authentication": "basic", "user": "a:b"}),
            json!({"kind": "web", "url": "https://h/", "authentication": "key"}),
            json!({"kind": "web", "url": "https://h/", "authentication": "key", "key": "k", "header": "Host"}),
            json!({"kind": "web", "url": "https://h/", "authentication": "bearer", "token": " "}),
            json!({"kind": "web", "url": "https://h/", "authentication": "windows"}),
            json!({"kind": "web", "url": "https://h/", "authentication": "bearer", "token": "a\nb"}),
            json!({"kind": "web", "url": "https://h/", "bogus": 1}),
            json!({"kind": "web", "url": 3}),
        ] {
            fails(&mut s, web_credentials, p);
        }
        let r = web_credentials(
            &mut s,
            &json!({"kind": "sharepoint", "url": "https://Contoso.example.com/sites/a/", "authentication": "bearer", "token": "tok-secret"}),
        )
        .unwrap();
        assert_eq!(r["url"], "https://contoso.example.com/sites/a");
        assert!(!r.to_string().contains("tok-secret"));
        let account = json!({"kind": "web", "url": "https://h/", "authentication": "windows", "user": "NET\\jane", "password": "tok-secret"});
        let r = web_credentials(&mut s, &account).unwrap();
        assert!(r["authentication"] == "windows" && !r.to_string().contains("tok-secret"));
        web_credentials(
            &mut s,
            &json!({"kind": "web", "url": "https://h/", "clear": true}),
        )
        .unwrap();
        for p in [
            json!({"source": "https://h/"}),
            json!({"source": "https://h/", "level": "secret"}),
            json!({"source": "not a url", "level": "public"}),
            json!({"kind": "bogus", "source": "x", "level": "public"}),
            json!({"source": "", "level": "public"}),
        ] {
            fails(&mut s, source_privacy, p);
        }
        // levels are the session's, kept with or without a model and across a new model
        source_privacy(
            &mut s,
            &json!({"kind": "sqlserver", "source": "SRV", "level": "public"}),
        )
        .unwrap();
        s.execute("model.new", &json!({"name": "M"})).unwrap();
        source_privacy(
            &mut s,
            &json!({"source": "https://contoso.example.com/sites/a", "level": "Organizational"}),
        )
        .unwrap();
        source_privacy(
            &mut s,
            &json!({"kind": "sqlserver", "source": "SRV", "level": "private"}),
        )
        .unwrap();
        let v = source_settings(&s, &json!({})).unwrap();
        let list = v["sources"].as_array().unwrap();
        assert_eq!(list.len(), 2, "{v}");
        let web = list.iter().find(|x| x["kind"] == "web").unwrap();
        assert_eq!(web["credential"], "bearer");
        assert_eq!(web["privacy"], "organizational");
        assert!(!v.to_string().contains("tok-secret"));
        let m = s.model.as_ref();
        assert_eq!(
            privacy_of(m, &s.privacy, "Q").level_of("sqlserver", "Srv").1,
            Some(PrivacyLevel::Private)
        );
        assert!(privacy_of(m, &s.privacy, "Q").enforce);
        assert!(
            m.is_some_and(|m| !m.annotations.iter().any(|a| a.name.contains("Privacy"))),
            "nothing is written in the model"
        );
        assert_eq!(
            source_privacy(
                &mut s,
                &json!({"kind": "sqlserver", "source": "srv", "clear": true})
            )
            .unwrap()["cleared"],
            true
        );
        assert!(source_settings(&s, &json!({"x": 1})).is_err());
    }
}
