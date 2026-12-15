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
/// Most privacy levels a session keeps.
const MAX_LEVELS: usize = 1000;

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

fn kind_param(p: &Value) -> Result<&'static str, String> {
    Ok(
        match opt_str(p, "kind")?.map(str::to_ascii_lowercase).as_deref() {
            None | Some("web") | Some("odata") | Some("sharepoint") => "web",
            Some("sqlserver") => "sqlserver",
            Some("postgresql") => "postgresql",
            Some("mysql") => "mysql",
            Some("mariadb") => "mariadb",
            Some("vertica") => "vertica",
            Some("db2") => "db2",
            Some("informix") => "informix",
            Some("saphana") => "saphana",
            Some("clickhouse") => "clickhouse",
            Some("kusto") => "kusto",
            Some("azurestorage") => "azurestorage",
            Some("exasol") => "exasol",
            Some("bigquery") => "bigquery",
            Some("starburst") => "starburst",
            Some("spark") => "spark",
            Some("impala") => "impala",
            Some("hivellap") => "hivellap",
            Some("azurehivellap") => "azurehivellap",
            Some("snowflake") => "snowflake",
            Some("databricks") => "databricks",
            Some("file") | Some("folder") => "file",
            Some(k) => {
                return Err(format!(
                    "unknown `kind` `{k}` (expected web, sqlserver, postgresql, mysql, mariadb, vertica, db2, informix, saphana, clickhouse, kusto, azurestorage, exasol, bigquery, starburst, spark, impala, hivellap, azurehivellap, snowflake, databricks or file)"
                ));
            }
        },
    )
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
        "basic" => {
            let user = str_param(p, "user")?;
            if user.is_empty()
                || user.len() > 1024
                || user.contains(':')
                || user.chars().any(char::is_control)
            {
                return Err("`user` must be a user name of 1 to 1024 bytes, without `:`".into());
            }
            Credential::Basic {
                user: user.to_string(),
                password: Secret::new(secret(p, "password")?),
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
        "windows" => {
            return Err(
                "Windows authentication is not supported by bicraft's web connectors: use basic, a Web API key \
                 or a bearer token"
                    .into(),
            );
        }
        other => {
            return Err(format!(
                "unknown `authentication` `{other}` (expected anonymous, basic, key or bearer)"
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
        "url" => Some(("web", value.to_string())),
        "server" if function.starts_with("Sql.") || function == "CommonDataService.Database" => {
            Some(("sqlserver", value.to_string()))
        }
        "server"
            if function.starts_with("PostgreSQL.")
                || function == "AzurePostgreSQL.Database"
                || function == "AmazonRedshift.Database" =>
        {
            Some(("postgresql", value.to_string()))
        }
        "server" if function.starts_with("MySQL.") || function == "AzureDatabaseForMySQL.Database" => {
            Some(("mysql", value.to_string()))
        }
        "server" if function == "MariaDB.Contents" => Some(("mariadb", value.to_string())),
        "server" if function == "Vertica.Database" => Some(("vertica", value.to_string())),
        "server" if function.starts_with("DB2.") => Some(("db2", value.to_string())),
        "server" if function.starts_with("Informix.") => Some(("informix", value.to_string())),
        "server" if function.starts_with("SapHana.") => Some(("saphana", value.to_string())),
        "server" if function == "ClickHouse.Database" => Some(("clickhouse", value.to_string())),
        "server" if function.starts_with("AzureDataExplorer.") || function.starts_with("Kusto.") => {
            Some(("kusto", value.to_string()))
        }
        "server" if function == "Exasol.Database" => Some(("exasol", value.to_string())),
        "server" if function == "StarburstPresto.Contents" => Some(("starburst", value.to_string())),
        "server" if function == "ApacheSpark.Tables" => Some(("spark", value.to_string())),
        "server" if function == "Impala.Database" => Some(("impala", value.to_string())),
        "server" if function == "ApacheHiveLLAP.Database" => Some(("hivellap", value.to_string())),
        "server" if function == "AzureHiveLLAP.Database" => Some(("azurehivellap", value.to_string())),
        "server" if function.starts_with("Snowflake.") => Some(("snowflake", value.to_string())),
        "host" if function.starts_with("Databricks") => Some(("databricks", value.to_string())),
        "path" | "folder" => Some(("file", value.to_string())),
        // an ODBC connection to a SQLite file is that file (BIcraft reads it as one)
        "connection_string" if function.starts_with("Odbc.") => {
            bicraft_data::m::sources::sqlite_file(value).map(|path| ("file", path))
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
            // `GoogleBigQuery.Database` names no server: the session's one BigQuery source
            if function == bicraft_bigquery::FUNCTION {
                let shown = bicraft_bigquery::SOURCE.to_string();
                let e = found
                    .entry(("bigquery".to_string(), normalize("bigquery", &shown)))
                    .or_insert_with(|| (shown, Vec::new()));
                if e.1.is_empty() {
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
    if s.bigquery_credentials.has() {
        let shown = bicraft_bigquery::SOURCE.to_string();
        found
            .entry(("bigquery".to_string(), normalize("bigquery", &shown)))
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
                "db2" => s.db2_credentials.get(&shown).map(|_| "database"),
                "informix" => s.informix_credentials.get(&shown).map(|_| "database"),
                "saphana" => s.hana_credentials.get(&shown).map(|_| "database"),
                "clickhouse" => s.clickhouse_credentials.get(&shown).map(|_| "database"),
                "kusto" => s.kusto_tokens.get(&shown).map(|_| "token"),
                "azurestorage" => s.azstorage_credentials.get(&shown).map(|c| c.kind()),
                "exasol" => s.exasol_credentials.get(&shown).map(|_| "database"),
                "bigquery" => s.bigquery_credentials.has().then_some("token"),
                "starburst" => s.starburst_credentials.get(&shown).map(|_| "database"),
                "spark" | "impala" | "hivellap" | "azurehivellap" => crate::hive::flavor(&kind)
                    .and_then(|f| s.hive_credentials.get(f, &shown))
                    .map(|c| if c.is_some() { "database" } else { "anonymous" }),
                "snowflake" | "databricks" => s.cloud_tokens.has(&kind, &shown).then_some("token"),
                _ => None,
            };
            // a web source's sign-in is kept for its exact prefix here
            let sign_in = match kind.as_str() {
                "web" | "sqlserver" if stored.is_none() => s.sign_ins.status(&kind, &key),
                "kusto" if stored.is_none() => s.sign_ins.status(&kind, &bicraft_kusto::key(&shown)),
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
