//! Get data and Enter data (G58, G59): the Navigator's read of a local source
//! (`source.navigate`), its Load of the checked items as one edit (`source.load`), and typed-in
//! tables (`table.enter_data`, read back by `table.entered_data`), docs/mcp.md "Get data".
//!
//! The queries come from `bicraft_data::m::navigate` and `bicraft_data::m::entered`; the tables
//! are made by `table.import`'s code (`pbix_struct::import`), so they get the same columns,
//! partitions and Desktop defaults.

use std::path::{Path, PathBuf};

use bicraft_data::m::entered::{self, Cell, EnteredType};
use bicraft_data::m::navigate::{NavKind, NavOptions};
use bicraft_data::{Culture, Limits, SourceOptions};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Most tables one `source.load` makes.
const MAX_LOAD: usize = 100;
/// Longest query `source.load` takes, in bytes.
const MAX_QUERY: usize = 1 << 20;

/// The model's query culture (`sourceQueryCulture`, else `culture`), `en-US` without one.
pub(crate) fn culture_name(s: &Session) -> String {
    s.model
        .as_ref()
        .and_then(crate::datasrc::query_culture)
        .unwrap_or_else(|| "en-US".to_string())
}

fn delimiter(p: &Value) -> Result<Option<char>, String> {
    let Some(d) = opt_str(p, "delimiter")? else {
        return Ok(None);
    };
    if d.eq_ignore_ascii_case("tab") || d == "\\t" {
        return Ok(Some('\t'));
    }
    let mut chars = d.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c != '"' && c != '\n' && c != '\r' => Ok(Some(c)),
        _ => Err("`delimiter` must be one character (or \"tab\")".into()),
    }
}

/// The folder file functions may read for `path`: the call's `data_root`, else the session's
/// when the path is under it, else the file's own folder (the folder itself for a folder).
fn nav_root(s: &Session, p: &Value, path: &Path, is_dir: bool) -> Result<PathBuf, String> {
    let own = || -> Result<PathBuf, String> {
        if is_dir {
            Ok(path.to_path_buf())
        } else {
            path.parent()
                .map(Path::to_path_buf)
                .ok_or_else(|| format!("`{}` has no folder", path.display()))
        }
    };
    match crate::datasrc::data_root_param(p)? {
        Some(Some(r)) => Ok(r),
        Some(None) => own(),
        None => match &s.data_root {
            Some(r) if under(path, r) => Ok(r.clone()),
            _ => own(),
        },
    }
}

fn under(path: &Path, root: &Path) -> bool {
    match (path.canonicalize(), root.canonicalize()) {
        (Ok(a), Ok(b)) => a.starts_with(b),
        _ => false,
    }
}

/// `source.navigate`: the items of a local source and the query of each.
pub(crate) fn source_navigate(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "path",
            "kind",
            "delimiter",
            "data_root",
            "detect_types",
            "server",
            "database",
            "query",
            "url",
            "connection",
            "warehouse",
            "role",
            "http_path",
            "protocol",
            "port",
            "encrypted",
            "project",
            "billing_project",
            "catalog",
            "account",
            "container",
        ],
    )?;
    let kind = opt_str(p, "kind")?.map(str::to_ascii_lowercase);
    if kind.as_deref() == Some("bigquery") {
        return navigate_bigquery(s, p);
    }
    if kind.as_deref() == Some("azurestorage") {
        return navigate_azstorage(s, p);
    }
    for k in ["account", "container"] {
        if p.get(k).is_some() {
            return Err(format!("`{k}` is taken by kind azurestorage"));
        }
    }
    for k in ["project", "billing_project"] {
        if p.get(k).is_some() {
            return Err(format!("`{k}` is taken by kind bigquery"));
        }
    }
    if p.get("protocol").is_some() && !matches!(kind.as_deref(), Some("spark" | "hivellap")) {
        return Err("`protocol` is taken by kind spark or hivellap".into());
    }
    if p.get("encrypted").is_some() && kind.as_deref() != Some("exasol") {
        return Err("`encrypted` is taken by kind exasol".into());
    }
    if p.get("port").is_some() && !matches!(kind.as_deref(), Some("clickhouse" | "starburst")) {
        return Err("`port` is taken by kind clickhouse or starburst".into());
    }
    if p.get("catalog").is_some() && kind.as_deref() != Some("starburst") {
        return Err("`catalog` is taken by kind starburst".into());
    }
    let pbids_path = p
        .get("path")
        .and_then(Value::as_str)
        .filter(|t| match kind.as_deref() {
            Some(k) => k == "pbids",
            None => t.to_ascii_lowercase().ends_with(".pbids"),
        });
    if kind.as_deref() == Some("pbids") || pbids_path.is_some() {
        let text = pbids_path.ok_or("kind pbids reads the .pbids file `path` names")?;
        let path = std::path::absolute(text).map_err(|e| format!("path `{text}`: {e}"))?;
        return navigate_pbids(s, p, &path);
    }
    if p.get("connection").is_some() {
        return Err("`connection` picks a connection of a .pbids file".into());
    }
    if let Some(k @ ("snowflake" | "databricks")) = kind.as_deref() {
        return navigate_cloud(
            s,
            p,
            if k == "snowflake" {
                "snowflake"
            } else {
                "databricks"
            },
        );
    }
    for k in ["warehouse", "role", "http_path"] {
        if p.get(k).is_some() {
            return Err(format!("`{k}` is taken by kind snowflake or databricks"));
        }
    }
    if kind.as_deref() == Some("postgresql") {
        return navigate_sql(s, p, "postgresql", Variant::Plain);
    }
    if kind.as_deref() == Some("mysql") {
        return navigate_sql(s, p, "mysql", Variant::Plain);
    }
    if kind.as_deref() == Some("mariadb") {
        return navigate_mariadb(s, p);
    }
    if kind.as_deref() == Some("vertica") {
        return navigate_vertica(s, p);
    }
    if kind.as_deref() == Some("azure_postgresql") {
        return navigate_sql(s, p, "postgresql", Variant::Azure);
    }
    if kind.as_deref() == Some("azure_mysql") {
        return navigate_sql(s, p, "mysql", Variant::Azure);
    }
    if kind.as_deref() == Some("amazon_redshift") {
        return navigate_sql(s, p, "postgresql", Variant::Redshift);
    }
    if kind.as_deref() == Some("db2") {
        return navigate_sql(s, p, "db2", Variant::Plain);
    }
    if kind.as_deref() == Some("informix") {
        return navigate_sql(s, p, "informix", Variant::Plain);
    }
    if kind.as_deref() == Some("clickhouse") {
        return navigate_clickhouse(s, p);
    }
    if kind.as_deref() == Some("kusto") {
        return navigate_kusto(s, p);
    }
    if kind.as_deref() == Some("dataverse") {
        return navigate_dataverse(s, p);
    }
    if kind.as_deref() == Some("dataverse_legacy") {
        return navigate_cds(s, p);
    }
    if kind.as_deref() == Some("business_central") {
        return navigate_business_central(s, p);
    }
    if kind.as_deref() == Some("saphana") {
        return navigate_sql(s, p, "saphana", Variant::Plain);
    }
    if kind.as_deref() == Some("exasol") {
        return crate::exasol::navigate(s, p);
    }
    if kind.as_deref() == Some("starburst") {
        return crate::starburst::navigate(s, p);
    }
    if let Some(flavor) = kind.as_deref().and_then(crate::hive::flavor) {
        return crate::hive::source_navigate(s, p, flavor);
    }
    let sql = kind.as_deref() == Some("sqlserver");
    if sql || p.get("server").is_some() {
        return navigate_sql(s, p, "sqlserver", Variant::Plain);
    }
    match kind.as_deref() {
        Some(k @ ("web" | "odata" | "sharepoint_folder" | "sharepoint_list" | "hdfs")) => {
            return navigate_url(s, p, k);
        }
        _ if p.get("url").is_some() => {
            return Err(
                "a `url` is read with kind web, odata, sharepoint_folder, sharepoint_list or hdfs".into(),
            );
        }
        _ => {}
    }
    let text = str_param(p, "path")?;
    if text.trim().is_empty() || text.contains('\0') {
        return Err("`path` must name a file or a folder".into());
    }
    let path = std::path::absolute(text).map_err(|e| format!("path `{text}`: {e}"))?;
    let meta = std::fs::metadata(&path).map_err(|e| format!("path `{text}`: {e}"))?;
    let kind = match opt_str(p, "kind")? {
        Some(k) => NavKind::from_name(k).ok_or_else(|| {
            format!("unknown `kind` `{k}` (expected excel, csv, json, xml, parquet, access, sqlite or folder)")
        })?,
        None if meta.is_dir() => NavKind::Folder,
        None => NavKind::from_extension(text).ok_or_else(|| {
            format!(
                "`{text}`: pass `kind` (excel, csv, json, xml, parquet, access, sqlite or folder); the extension does not say"
            )
        })?,
    };
    if (kind == NavKind::Folder) != meta.is_dir() {
        return Err(if meta.is_dir() {
            format!("`{text}` is a folder: use kind folder")
        } else {
            format!("`{text}` is a file, not a folder")
        });
    }
    let nav = NavOptions {
        delimiter: delimiter(p)?,
        no_types: !opt_bool(p, "detect_types")?.unwrap_or(true),
    };
    let root = nav_root(s, p, &path, meta.is_dir())?;
    let culture = culture_name(s);
    let opts = SourceOptions {
        limits: Limits::default(),
        file_roots: vec![root.clone()],
        culture: Some(culture),
        ..SourceOptions::default()
    };
    let path_text = path.display().to_string();
    let items = bicraft_data::m::navigate::navigate(kind, &path_text, &opts, &nav)
        .map_err(|e| crate::datasrc::describe(&e, Some(&root)))?;
    let truncated = items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| {
            let mut v = json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden});
            if let Some(e) = i.error {
                v["error"] = json!(e);
            }
            v
        })
        .collect();
    Ok(json!({
        "kind": kind.name(),
        "path": path_text,
        "data_root": root.display().to_string(),
        "items": items,
        "truncated": truncated,
    }))
}

/// `source.navigate` on a `.pbids` file: the Navigator of its connection `connection` (1-based,
/// default 1). A local file or folder is listed at once (a relative path is read from the
/// `.pbids` file's folder; in server mode it must stay under the root); a database or a URL is
/// not contacted: the answer's `navigate` holds the `source.navigate` parameters that list it,
/// to run once its credentials are set (`items` is then empty and `connect` says so).
fn navigate_pbids(s: &Session, p: &Value, path: &Path) -> Result<Value, String> {
    for k in ["server", "database", "query", "url"] {
        if p.get(k).is_some() {
            return Err(format!(
                "a .pbids file names its own source: `{k}` is not taken with it"
            ));
        }
    }
    let bytes = {
        let len = std::fs::metadata(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .len();
        if len > crate::readers::MAX_TEXT_BYTES {
            return Err(format!(
                "{}: {len} bytes, too large for a .pbids file",
                path.display()
            ));
        }
        std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?
    };
    let connections = crate::readers::pbids_navigation(&bytes)?;
    let count = connections.len();
    let n = match p.get("connection").filter(|x| !x.is_null()) {
        None => 1,
        Some(x) => x
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=count).contains(n))
            .ok_or_else(|| format!("`connection` must be a whole number from 1 to {count}"))?,
    };
    let chosen = connections
        .get(n - 1)
        .ok_or("internal: connection out of range")?
        .clone();
    if let Some(why) = chosen.get("reason").and_then(Value::as_str) {
        return Err(why.to_string());
    }
    let mut params = chosen.get("navigate").cloned().unwrap_or(Value::Null);
    let network = chosen.get("network").and_then(Value::as_bool) == Some(true);
    let protocol = chosen.get("protocol").cloned().unwrap_or(Value::Null);
    let about = json!({
        "path": path.display().to_string(),
        "connection": n,
        "connections": connections,
        "protocol": protocol,
    });
    if network {
        return Ok(json!({
            "kind": "pbids",
            "path": path.display().to_string(),
            "pbids": about,
            "navigate": params,
            "items": [],
            "truncated": false,
            "connect": "this source is reached over the network: run source.navigate with `navigate` \
                        (after source.credentials when it needs a login)",
        }));
    }
    // a local source: its path, from the .pbids file's folder when relative
    let inner = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or("internal: a local source without a path")?;
    let inner = if Path::new(inner).is_absolute() {
        PathBuf::from(inner)
    } else {
        path.parent()
            .map_or_else(|| PathBuf::from(inner), |d| d.join(inner))
    };
    if let Some(server) = s.server_config()
        && !server.contains(&inner)
    {
        return Err("server mode: the .pbids file's source leaves the workspace root".into());
    }
    if let Some(o) = params.as_object_mut() {
        o.insert("path".into(), json!(inner.display().to_string()));
        for k in ["delimiter", "data_root", "detect_types"] {
            if let Some(x) = p.get(k) {
                o.insert(k.into(), x.clone());
            }
        }
    }
    let mut out = source_navigate(s, &params)?;
    if let Some(o) = out.as_object_mut() {
        o.insert("pbids".into(), about);
    }
    Ok(out)
}

/// Longest native query `source.navigate` takes, in bytes.
const MAX_NATIVE_QUERY: usize = 256 << 10;

/// The connector function a PostgreSQL or MySQL server's Navigator writes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Variant {
    /// `PostgreSQL.Database`, `MySQL.Database`, …
    Plain,
    /// `AzurePostgreSQL.Database`, `AzureDatabaseForMySQL.Database`.
    Azure,
    /// `AmazonRedshift.Database` (the PostgreSQL connector).
    Redshift,
}

/// `source.navigate {kind: sqlserver | postgresql | mysql | db2 | informix | saphana | azure_postgresql |
/// azure_mysql | amazon_redshift}`: the tables and views of a SQL Server, PostgreSQL, MySQL, IBM
/// Db2, IBM Informix or Amazon Redshift database or an SAP HANA server (no `database`: the user's own) through
/// its connector (network access to the server named;
/// the credentials of the session's `source.credentials`, else of the environment). With
/// [`Variant::Azure`], a PostgreSQL or MySQL server's items are written over the Azure
/// connector's function (`AzurePostgreSQL.Database`, `AzureDatabaseForMySQL.Database`), with
/// [`Variant::Redshift`] over `AmazonRedshift.Database`, run by the PostgreSQL or MySQL connector
/// over TLS only.
fn navigate_sql(s: &Session, p: &Value, kind: &'static str, variant: Variant) -> Result<Value, String> {
    let what = match (kind, variant) {
        (_, Variant::Redshift) => "Amazon Redshift",
        ("postgresql", Variant::Azure) => "Azure Database for PostgreSQL",
        ("mysql", Variant::Azure) => "Azure Database for MySQL",
        ("postgresql", _) => "PostgreSQL",
        ("mysql", _) => "MySQL",
        ("db2", _) => "Db2",
        ("informix", _) => "Informix",
        ("saphana", _) => "SAP HANA",
        _ => "SQL Server",
    };
    if p.get("path").is_some() || p.get("delimiter").is_some() {
        return Err(format!(
            "a {what} source takes `server` and `database`, not `path`"
        ));
    }
    let server = str_param(p, "server")?.trim();
    let database = if kind == "saphana" {
        if p.get("database").is_some() {
            return Err(format!(
                "a {what} source takes `server` only: it reads the user's own database"
            ));
        }
        "-"
    } else {
        str_param(p, "database")?.trim()
    };
    if server.is_empty() || database.is_empty() {
        return Err(format!(
            "`server` and `database` must name a {what} server and one of its databases"
        ));
    }
    let query = opt_str(p, "query")?.map(str::trim).filter(|q| !q.is_empty());
    if query.is_some_and(|q| q.len() > MAX_NATIVE_QUERY) {
        return Err(format!("the query is longer than {MAX_NATIVE_QUERY} bytes"));
    }
    if variant == Variant::Redshift && query.is_some() {
        return Err(format!(
            "{what} takes no SQL statement here; run one with Value.NativeQuery on AmazonRedshift.Database"
        ));
    }
    if variant == Variant::Azure && query.is_some() {
        return Err(format!(
            "{what} takes no SQL statement here; use kind {kind} for a native query"
        ));
    }
    let (connectors, _) = crate::refresh::connectors(s, &[kind.to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let items = match (kind, variant) {
        (_, Variant::Redshift) => bicraft_data::m::navigate::amazon_redshift(server, database, &opts),
        ("postgresql", Variant::Azure) => {
            bicraft_data::m::navigate::azure_postgresql(server, database, &opts).map(|i| (i, false))
        }
        ("mysql", Variant::Azure) => {
            bicraft_data::m::navigate::azure_mysql(server, database, &opts).map(|i| (i, false))
        }
        ("postgresql", _) => {
            bicraft_data::m::navigate::postgresql(server, database, query, &opts).map(|i| (i, false))
        }
        ("mysql", _) => bicraft_data::m::navigate::mysql(server, database, query, &opts).map(|i| (i, false)),
        ("db2", _) => bicraft_data::m::navigate::db2(server, database, query, &opts).map(|i| (i, false)),
        ("informix", _) => {
            bicraft_data::m::navigate::informix(server, database, query, &opts).map(|i| (i, false))
        }
        ("saphana", _) => bicraft_data::m::navigate::hana(server, query, &opts).map(|i| (i, false)),
        _ => bicraft_data::m::navigate::sql_server(server, database, query, &opts).map(|i| (i, false)),
    }
    .map_err(|e| crate::datasrc::describe(&e, None))?;
    let (items, stopped) = items;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    let mut out = json!({
        "kind": match variant {
            Variant::Azure => format!("azure_{kind}"),
            Variant::Redshift => "amazon_redshift".to_string(),
            Variant::Plain => kind.to_string(),
        },
        "server": server,
        "database": database,
        "items": items,
        "truncated": truncated,
        "allow_connectors": [kind],
    });
    if kind == "saphana"
        && let Some(o) = out.as_object_mut()
    {
        o.remove("database");
    }
    Ok(out)
}

/// `source.navigate {kind: mariadb, server, database?}`: the tables and views of a MariaDB server
/// through the MariaDB connector, every database's or only `database`'s (else the one the server
/// text names after a `;`), each item's `m` the navigation query of `MariaDB.Contents`.
fn navigate_mariadb(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "database"])?;
    let server = str_param(p, "server")?.trim();
    let (host, named) = bicraft_mysql::server::split_mariadb(server);
    bicraft_mysql::server::parse(host)?;
    let database = opt_str(p, "database")?.map(str::trim).filter(|d| !d.is_empty());
    if let (Some(a), Some(b)) = (named, database)
        && a != b
    {
        return Err(format!(
            "the server text names the database `{a}` and `database` names `{b}`"
        ));
    }
    let (connectors, _) = crate::refresh::connectors(s, &["mariadb".to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    // the database written as given: an argument, or inside the server text
    let (items, stopped) = bicraft_data::m::navigate::mariadb(server, database, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    let mut out = json!({
        "kind": "mariadb",
        "server": server,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["mariadb"],
    });
    if let (Some(d), Some(o)) = (database.or(named), out.as_object_mut()) {
        o.insert("database".into(), json!(d));
    }
    Ok(out)
}

/// `source.navigate {kind: clickhouse, server, port?, database?}`: the tables and views of each
/// database of a ClickHouse server (of `database` alone when given) through the ClickHouse
/// connector, each item's `m` the navigation query of `ClickHouse.Database`.
fn navigate_clickhouse(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "port", "database"])?;
    let text = str_param(p, "server")?.trim();
    // `host:port` in the server text (the gallery's field) when `port` is not given
    let (server, in_text) = bicraft_clickhouse::host_port(text, bicraft_clickhouse::DEFAULT_PORT)?;
    let server = server.as_str();
    let port = match p.get("port") {
        None | Some(Value::Null) => in_text,
        Some(v) => v
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or("`port` must be a whole number from 1 to 65535")?,
    };
    let database = opt_str(p, "database")?.map(str::trim).filter(|d| !d.is_empty());
    let (connectors, _) = crate::refresh::connectors(s, &["clickhouse".to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let (items, stopped) = bicraft_data::m::navigate::clickhouse(server, port, database, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    let mut out = json!({
        "kind": "clickhouse",
        "server": server,
        "port": port,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["clickhouse"],
    });
    if let (Some(d), Some(o)) = (database, out.as_object_mut()) {
        o.insert("database".into(), json!(d));
    }
    Ok(out)
}

/// `source.navigate {kind: bigquery, project?, billing_project?}`: the tables and views of each
/// dataset of each project the session's token can list (of `project` alone when given) through
/// the BigQuery connector, each item's `m` the navigation query of `GoogleBigQuery.Database`
/// (with `[BillingProject = …]` when `billing_project` is given).
fn navigate_bigquery(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "project", "billing_project"])?;
    let name = |k: &str| -> Result<Option<&str>, String> {
        let v = opt_str(p, k)?.map(str::trim).filter(|v| !v.is_empty());
        if v.is_some_and(|v| v.chars().count() > 1024 || v.chars().any(char::is_control)) {
            return Err(format!("`{k}` must be a project id of at most 1024 characters"));
        }
        Ok(v)
    };
    let (project, billing) = (name("project")?, name("billing_project")?);
    let (connectors, _) = crate::refresh::connectors(s, &["bigquery".to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let (items, stopped) = bicraft_data::m::navigate::bigquery(billing, project, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    let mut out = json!({
        "kind": "bigquery",
        "server": bicraft_bigquery::SOURCE,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["bigquery"],
    });
    if let Some(v) = project {
        out["project"] = json!(v);
    }
    if let Some(v) = billing {
        out["billing_project"] = json!(v);
    }
    Ok(out)
}

/// `source.navigate {kind: dataverse, server}`: the tables of a Dataverse environment over its
/// TDS endpoint through the SQL Server connector (Microsoft Entra sign-in only), each item's `m`
/// the navigation query of `CommonDataService.Database(server)`.
fn navigate_dataverse(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server"])?;
    let server = str_param(p, "server")?.trim();
    bicraft_sqlserver::server::parse(server)?;
    let (connectors, _) = crate::refresh::connectors(s, &["sqlserver".to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let items = bicraft_data::m::navigate::dataverse(server, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    Ok(json!({
        "kind": "dataverse",
        "server": server,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["sqlserver"],
    }))
}

/// `source.navigate {kind: azurestorage, account, container?} | {kind: azurestorage, url}`: an
/// account's containers (each item a container's files, their loadable columns), one container's
/// files as a folder's (its file list and its CSV files appended, `navigate::file_list`), or a
/// Data Lake folder's files the same way, through the Azure Storage connector.
fn navigate_azstorage(s: &Session, p: &Value) -> Result<Value, String> {
    use bicraft_data::connect::{Arg, RemoteQuery, RemoteValue};
    use bicraft_data::m::sources::text_literal;
    allow(
        p,
        &["kind", "account", "url", "container", "delimiter", "detect_types"],
    )?;
    let nav = NavOptions {
        delimiter: delimiter(p)?,
        no_types: !opt_bool(p, "detect_types")?.unwrap_or(true),
    };
    let files = |source: String, name: &str| -> Result<Vec<Value>, String> {
        let (connectors, _) = crate::refresh::connectors(s, &["azurestorage".to_string()], false)?;
        let opts = SourceOptions {
            limits: Limits::default(),
            culture: Some(culture_name(s)),
            connectors,
            ..SourceOptions::default()
        };
        let items = bicraft_data::m::navigate::file_list(&source, name, &opts, &nav)
            .map_err(|e| crate::datasrc::describe(&e, None))?;
        Ok(items
            .into_iter()
            .map(|i| {
                let mut v = json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden});
                if let Some(e) = i.error {
                    v["error"] = json!(e);
                }
                v
            })
            .collect())
    };
    // a Data Lake URL: its files, as a folder's
    if let Some(url) = opt_str(p, "url")?.map(str::trim) {
        if p.get("account").is_some() || p.get("container").is_some() {
            return Err(
                "give `account` (Azure Blob Storage, with an optional `container`) or `url` (Azure Data Lake \
                 Storage Gen2), not both"
                    .into(),
            );
        }
        let e = bicraft_azstorage::endpoint(url, bicraft_azstorage::Service::Dfs)?;
        let name = e.segments.last().ok_or(
            "a Data Lake `url` names a filesystem: https://<account>.dfs.core.windows.net/<filesystem>[/<folder>]",
        )?;
        let source = format!(
            "AzureStorage.DataLake({})",
            text_literal(url.trim_end_matches('/'))
        );
        return Ok(json!({
            "kind": "azurestorage",
            "url": url,
            "items": files(source, name)?,
            "truncated": false,
            "allow_connectors": ["azurestorage"],
        }));
    }
    let account = crate::azstorage::account_param(p)?.trim();
    // one container: its files, as a folder's
    if let Some(container) = opt_str(p, "container")?.map(str::trim) {
        if container.is_empty() {
            return Err("`container` is empty: give a container's name, or leave it out to list them".into());
        }
        let source = format!(
            "AzureStorage.Blobs({}){{[Name={}]}}[Data]",
            text_literal(account),
            text_literal(container)
        );
        return Ok(json!({
            "kind": "azurestorage",
            "account": bicraft_azstorage::key(account),
            "container": container,
            "items": files(source, container)?,
            "truncated": false,
            "allow_connectors": ["azurestorage"],
        }));
    }
    // an account: its containers, each item a container's files (the columns that load)
    let connector = crate::azstorage::connector(s)?;
    let mut source = bicraft_data::connect::Connector::open(
        connector.as_ref(),
        "AzureStorage.Blobs",
        &[Arg::Text(account.to_string())],
    )
    .map_err(|e| e.message)?;
    // the containers past the Navigator's first MAX_ITEMS are counted, up to a bound
    let max = bicraft_data::m::navigate::MAX_ITEMS;
    let rows = source
        .fetch(&RemoteQuery::default(), 100 * max)
        .map_err(|e| e.message)?;
    let truncated = rows.rows.len() > max;
    let items: Vec<Value> = rows
        .rows
        .iter()
        .filter_map(|r| match r.first() {
            Some(RemoteValue::Text(n)) => Some(n.as_str()),
            _ => None,
        })
        .take(max)
        .map(|n| {
            let m = format!(
                "let\n    Source = AzureStorage.Blobs({}),\n    Container = Source{{[Name={}]}}[Data],\n    \
                 #\"Removed Other Columns\" = Table.SelectColumns(Container,{})\nin\n    #\"Removed Other Columns\"",
                text_literal(account),
                text_literal(n),
                bicraft_data::m::navigate::FOLDER_COLUMNS
            );
            json!({"name": n, "kind": "Folder", "m": m, "hidden": false})
        })
        .collect();
    Ok(json!({
        "kind": "azurestorage",
        "account": bicraft_azstorage::key(account),
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["azurestorage"],
    }))
}

/// The evaluation options of a Navigator listing through the OData connector.
fn odata_listing(s: &Session) -> Result<SourceOptions, String> {
    let (connectors, _) = crate::refresh::connectors(s, &["odata".to_string()], false)?;
    Ok(SourceOptions {
        limits: Limits::default(),
        culture: Some(culture_name(s)),
        connectors,
        ..SourceOptions::default()
    })
}

/// `source.navigate {kind: dataverse_legacy, url}`: the entity sets of a Dataverse environment's
/// Web API through Common Data Service (legacy) (Microsoft Entra sign-in only), each item's `m`
/// the navigation query of `Cds.Entities(url)` (docs/formats/dynamics.md).
fn navigate_cds(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url"])?;
    let url = str_param(p, "url")?.trim();
    bicraft_webdata::http::check_url(url).map_err(|e| e.message)?;
    if url.len() > MAX_URL {
        return Err(format!("`url` is longer than {MAX_URL} bytes"));
    }
    let items = bicraft_data::m::navigate::cds_entities(url, &odata_listing(s)?)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    Ok(json!({
        "kind": "dataverse_legacy",
        "url": url,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["odata"],
    }))
}

/// `source.navigate {kind: business_central, environment, company?}`: the entity sets of the
/// standard API of each company of a Business Central environment (of `company` alone when given)
/// through the OData connector (Microsoft Entra sign-in only), each item's `m` the navigation
/// query of `Dynamics365BusinessCentral.ApiContentsWithOptions` (docs/formats/dynamics.md).
fn navigate_business_central(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "environment", "company"])?;
    let environment = str_param(p, "environment")?.trim();
    let company = opt_str(p, "company")?.map(str::trim).filter(|c| !c.is_empty());
    if environment.is_empty() || environment.len() > 64 || company.is_some_and(|c| c.len() > 1024) {
        return Err("`environment` must be 1 to 64 characters and `company` at most 1024 bytes".into());
    }
    let (items, truncated) =
        bicraft_data::m::navigate::business_central(environment, company, &odata_listing(s)?)
            .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = truncated || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    let mut out = json!({
        "kind": "business_central",
        "environment": environment,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["odata"],
    });
    if let Some(c) = company {
        out["company"] = json!(c);
    }
    Ok(out)
}

/// `source.navigate {kind: kusto, server, database?}`: the tables of each database of an Azure
/// Data Explorer cluster (of `database` alone when given) through the Azure Data Explorer
/// connector, each item's `m` the navigation query of `AzureDataExplorer.Contents` (one database)
/// or `AzureDataExplorer.Databases`. The cluster is written as a URL, `https://` added to a bare
/// host.
fn navigate_kusto(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "database"])?;
    let text = str_param(p, "server")?.trim();
    bicraft_kusto::cluster(text)?;
    let cluster = if text.contains("://") {
        text.trim_end_matches('/').to_string()
    } else {
        format!("https://{}", bicraft_kusto::key(text))
    };
    let database = opt_str(p, "database")?.map(str::trim).filter(|d| !d.is_empty());
    let (connectors, _) = crate::refresh::connectors(s, &["kusto".to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let (items, stopped) = bicraft_data::m::navigate::kusto(&cluster, database, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    let mut out = json!({
        "kind": "kusto",
        "server": cluster,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["kusto"],
    });
    if let (Some(d), Some(o)) = (database, out.as_object_mut()) {
        o.insert("database".into(), json!(d));
    }
    Ok(out)
}

/// `source.navigate {kind: vertica, server, database}`: the tables and views of a Vertica
/// database through the Vertica connector, each schema's, each item's `m` the navigation query of
/// `Vertica.Database`.
fn navigate_vertica(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "database"])?;
    let server = str_param(p, "server")?.trim();
    bicraft_postgres::server::parse_vertica(server)?;
    let database = str_param(p, "database")?.trim();
    if database.is_empty() {
        return Err("`database` must name a Vertica database".into());
    }
    let (connectors, _) = crate::refresh::connectors(s, &["vertica".to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let (items, stopped) = bicraft_data::m::navigate::vertica(server, database, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    Ok(json!({
        "kind": "vertica",
        "server": server,
        "database": database,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["vertica"],
    }))
}

/// `source.navigate {kind: snowflake | databricks}`: the tables and views of a Snowflake account
/// (`server`, `warehouse`, `role?`) or a Databricks SQL warehouse (`server`, `http_path`), every
/// database or catalog's or only `database`'s, through its connector (network access to the host
/// named; the token of the session's `source.credentials`, else of the environment).
fn navigate_cloud(s: &Session, p: &Value, kind: &'static str) -> Result<Value, String> {
    let snow = kind == "snowflake";
    let (what, needs, refused): (&str, &str, &[&str]) = if snow {
        (
            "Snowflake",
            "warehouse",
            &["path", "delimiter", "url", "query", "http_path"],
        )
    } else {
        (
            "Databricks",
            "http_path",
            &["path", "delimiter", "url", "query", "warehouse", "role"],
        )
    };
    for k in refused {
        if p.get(*k).is_some() {
            return Err(format!("a {what} source takes `server` and `{needs}`, not `{k}`"));
        }
    }
    let server = str_param(p, "server")?.trim();
    let second = str_param(p, needs)?.trim();
    let database = opt_str(p, "database")?.map(str::trim).filter(|d| !d.is_empty());
    let role = opt_str(p, "role")?.map(str::trim).filter(|r| !r.is_empty());
    for (name, v) in [("database", database), ("role", role), (needs, Some(second))] {
        if v.is_some_and(|v| v.chars().count() > 255 || v.chars().any(char::is_control)) {
            return Err(format!("`{name}` must be a name of at most 255 characters"));
        }
    }
    // the connector's own checks, before any request
    if snow {
        bicraft_snowflake::parse_host(server)?;
        if second.is_empty() {
            return Err("`warehouse` must name a Snowflake warehouse".into());
        }
    } else {
        bicraft_databricks::parse_host(server)?;
        bicraft_databricks::parse_warehouse(second)?;
    }
    let (connectors, _) = crate::refresh::connectors(s, &[kind.to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let (items, stopped) = if snow {
        bicraft_data::m::navigate::snowflake(server, second, role, database, &opts)
    } else {
        bicraft_data::m::navigate::databricks(server, second, database, &opts)
    }
    .map_err(|e| crate::datasrc::describe(&e, None))?;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    let mut out = json!({
        "kind": kind,
        "server": server,
        "items": items,
        "truncated": stopped,
        "allow_connectors": [kind],
    });
    out[needs] = json!(second);
    if let Some(d) = database {
        out["database"] = json!(d);
    }
    if let Some(r) = role {
        out["role"] = json!(r);
    }
    Ok(out)
}

/// Longest URL `source.navigate` takes, in bytes.
const MAX_URL: usize = 8 << 10;

/// `source.navigate {kind: web | odata, url}`: a web resource read through the Web connector
/// (JSON or delimited text), or an OData feed's entity sets through the OData connector (network
/// access to the URL named, anonymously).
fn navigate_url(s: &Session, p: &Value, kind: &str) -> Result<Value, String> {
    for k in ["path", "server", "database", "query"] {
        if p.get(k).is_some() {
            return Err(format!("a {kind} source takes `url`, not `{k}`"));
        }
    }
    let url = str_param(p, "url")?.trim();
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) || url.len() > MAX_URL {
        return Err(format!(
            "`url` must be an http:// or https:// address of at most {MAX_URL} bytes"
        ));
    }
    let family = if kind.starts_with("sharepoint") {
        "sharepoint"
    } else {
        kind
    };
    let (connectors, _) = crate::refresh::connectors(s, &[family.to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let nav = NavOptions {
        delimiter: delimiter(p)?,
        no_types: !opt_bool(p, "detect_types")?.unwrap_or(true),
    };
    let items = if kind == "web" {
        bicraft_data::m::navigate::web(url, &opts, &nav)
    } else if kind == "sharepoint_folder" {
        bicraft_data::m::navigate::sharepoint_folder(url, &opts, &nav)
    } else if kind == "sharepoint_list" {
        bicraft_data::m::navigate::sharepoint_list(url, &opts)
    } else if kind == "hdfs" {
        bicraft_data::m::navigate::hdfs_folder(url, &opts, &nav)
    } else {
        if p.get("delimiter").is_some() {
            return Err("an OData feed takes no `delimiter`".into());
        }
        bicraft_data::m::navigate::odata(url, &opts)
    }
    .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| {
            let mut v = json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden});
            if let Some(e) = i.error {
                v["error"] = json!(e);
            }
            v
        })
        .collect();
    Ok(json!({
        "kind": kind,
        "url": url,
        "items": items,
        "truncated": truncated,
        "allow_connectors": [family],
    }))
}

/// `source.load`: one import table per item, as one edit (all or nothing).
pub(crate) fn source_load(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["tables", "data_root", "allow_connectors"])?;
    let list = p
        .get("tables")
        .and_then(Value::as_array)
        .ok_or("`tables` must be a list of {name, m}")?;
    if list.is_empty() || list.len() > MAX_LOAD {
        return Err(format!("`tables` holds 1 to {MAX_LOAD} tables"));
    }
    let mut calls = Vec::with_capacity(list.len());
    for (i, t) in list.iter().enumerate() {
        allow(t, &["name", "m"]).map_err(|e| format!("tables[{i}]: {e}"))?;
        let name = str_param(t, "name").map_err(|e| format!("tables[{i}]: {e}"))?;
        let m = str_param(t, "m").map_err(|e| format!("tables[{i}]: {e}"))?;
        if m.len() > MAX_QUERY {
            return Err(format!("tables[{i}]: the query is longer than {MAX_QUERY} bytes"));
        }
        if calls
            .iter()
            .any(|c: &Value| c["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)))
        {
            return Err(format!("two tables are named `{name}`"));
        }
        let mut c = json!({"name": name, "m": m});
        for k in ["data_root", "allow_connectors"] {
            if let Some(v) = p.get(k) {
                c[k] = v.clone();
            }
        }
        calls.push(c);
    }
    let saved = (
        s.model.clone(),
        s.model_error.clone(),
        s.dirty,
        s.data_root.clone(),
    );
    let mut done = Vec::with_capacity(calls.len());
    let mut names = Vec::with_capacity(calls.len());
    for c in &calls {
        match crate::pbix_struct::import(s, c, false, false) {
            Ok(v) => {
                names.push(c["name"].as_str().unwrap_or_default().to_string());
                done.push(v);
            }
            Err(e) => {
                (s.model, s.model_error, s.dirty, s.data_root) = saved;
                return Err(format!("table `{}`: {e}", c["name"].as_str().unwrap_or("")));
            }
        }
    }
    let mut out = json!({ "tables": done });
    // Desktop's Load autodetects the new tables' relationships (File › Options › Data load)
    match crate::editor_settings::autodetect_after_load(s, &names) {
        Ok(Some(added)) => out["autodetected"] = added,
        Ok(None) => {}
        // the tables are loaded: the load still succeeds, with why nothing was added
        Err(e) => out["warnings"] = json!([format!("autodetect after load added nothing: {e}")]),
    }
    Ok(out)
}

/// A column of `table.enter_data`: `"Name"` or `{name, type?}` (`auto` or no type: detected).
fn column(v: &Value, i: usize) -> Result<(String, Option<EnteredType>), String> {
    let (name, ty) = match v {
        Value::String(n) => (n.as_str(), None),
        Value::Object(_) => {
            allow(v, &["name", "type"]).map_err(|e| format!("columns[{i}]: {e}"))?;
            (
                str_param(v, "name").map_err(|e| format!("columns[{i}]: {e}"))?,
                opt_str(v, "type").map_err(|e| format!("columns[{i}]: {e}"))?,
            )
        }
        _ => return Err(format!("columns[{i}] must be a name or {{name, type}}")),
    };
    let ty = match ty {
        None => None,
        Some(t) if t.eq_ignore_ascii_case("auto") => None,
        Some(t) => Some(EnteredType::from_name(t).ok_or_else(|| {
            format!(
                "columns[{i}]: unknown type `{t}` (expected auto, text, whole, number, fixed, date, datetime or logical)"
            )
        })?),
    };
    Ok((name.to_string(), ty))
}

fn cell(v: &Value, r: usize, c: usize) -> Result<Cell, String> {
    Ok(match v {
        Value::Null => Cell::Null,
        Value::String(t) => Cell::Text(t.clone()),
        Value::Bool(b) => Cell::Logical(*b),
        Value::Number(n) => Cell::Number(
            n.as_f64()
                .ok_or_else(|| format!("rows[{r}][{c}] is not a number a cell can hold"))?,
        ),
        _ => {
            return Err(format!(
                "rows[{r}][{c}] must be text, a number, true/false or null"
            ));
        }
    })
}

/// `table.enter_data`: a table typed in, stored as Desktop's Enter data query.
pub(crate) fn table_enter_data(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "columns",
            "rows",
            "culture",
            "replace",
            "hidden",
            "description",
        ],
    )?;
    let name = str_param(p, "name")?.to_string();
    crate::edit::check_name("table", &name)?;
    let cols = p
        .get("columns")
        .and_then(Value::as_array)
        .ok_or("`columns` must be a list of names or {name, type}")?;
    if cols.len() > entered::MAX_COLUMNS {
        return Err(format!("at most {} columns", entered::MAX_COLUMNS));
    }
    let columns = cols
        .iter()
        .enumerate()
        .map(|(i, c)| column(c, i))
        .collect::<Result<Vec<_>, _>>()?;
    let rows = match p.get("rows") {
        None | Some(Value::Null) => &Vec::new(),
        Some(Value::Array(a)) => a,
        Some(_) => return Err("`rows` must be a list of rows (lists of cells)".into()),
    };
    if rows.len().saturating_mul(columns.len().max(1)) > entered::MAX_CELLS {
        return Err(format!(
            "an entered table holds at most {} cells",
            entered::MAX_CELLS
        ));
    }
    let mut cells = Vec::with_capacity(rows.len());
    for (r, row) in rows.iter().enumerate() {
        let row = row
            .as_array()
            .ok_or_else(|| format!("rows[{r}] must be a list of cells"))?;
        cells.push(
            row.iter()
                .enumerate()
                .map(|(c, v)| cell(v, r, c))
                .collect::<Result<Vec<_>, _>>()?,
        );
    }
    let query = culture_name(s);
    let input = match opt_str(p, "culture")? {
        Some(c) => c.to_string(),
        None => query.clone(),
    };
    let e = entered::build(
        &columns,
        &cells,
        Culture::from_name(&input),
        Culture::from_name(&query),
    )
    .map_err(|e| e.to_string())?;
    // the query must load the values typed in
    let opts = SourceOptions {
        culture: Some(query.clone()),
        ..SourceOptions::default()
    };
    let loaded =
        bicraft_data::m::load_m_with(&e.m, &opts).map_err(|err| format!("internal check failed: {err}"))?;
    let values: Vec<_> = loaded.columns().iter().map(|c| c.values.clone()).collect();
    if values != e.values {
        return Err("internal check failed: the Enter data query does not load the values typed in".into());
    }
    let replace = opt_bool(p, "replace")?.unwrap_or(false);
    let mut call = json!({"name": name, "m": e.m});
    for k in ["hidden", "description"] {
        if let Some(v) = p.get(k) {
            call[k] = v.clone();
        }
    }
    // no file is read: the session's data root is left alone
    let mut out = crate::pbix_struct::import(s, &call, replace, false)?;
    out["types"] = json!(
        e.columns
            .iter()
            .map(|(n, t)| json!({"name": n, "type": t.name()}))
            .collect::<Vec<_>>()
    );
    out["culture"] = json!(query);
    Ok(out)
}

/// `table.entered_data`: the columns, types and cells of a table typed in, for Edit data.
pub(crate) fn table_entered_data(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name"])?;
    let name = str_param(p, "name")?;
    let model = s.model.as_ref().ok_or("no model is open (file.open first)")?;
    let t = model
        .tables
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| format!("no table named `{name}`"))?;
    let [part] = t.partitions.as_slice() else {
        return Err(format!(
            "table `{}` has {} partitions, not one",
            t.name,
            t.partitions.len()
        ));
    };
    let m = part
        .expression
        .as_deref()
        .filter(|_| part.source_type.eq_ignore_ascii_case("m"))
        .ok_or_else(|| format!("table `{}` is not loaded by a Power Query (M) query", t.name))?;
    if !entered::is_entered(m) {
        return Err(format!(
            "table `{}` was not entered as data (Enter data or a #table literal): edit its query instead",
            t.name
        ));
    }
    let culture = culture_name(s);
    let opts = SourceOptions {
        culture: Some(culture.clone()),
        ..SourceOptions::default()
    };
    let e = entered::read(m, &opts).map_err(|e| format!("table `{}`: {e}", t.name))?;
    Ok(json!({
        "name": t.name,
        "columns": e.columns.iter().map(|(n, ty)| json!({"name": n, "type": ty.name()})).collect::<Vec<_>>(),
        "rows": e.texts,
        "culture": culture,
        "shape": if m.contains("Binary.Decompress") { "enter_data" } else { "table_literal" },
    }))
}

/// Whether table `t`'s data was typed in (the snapshot's `entered_data`, for Edit data).
pub(crate) fn is_entered_table(t: &bicraft_model::Table) -> bool {
    match t.partitions.as_slice() {
        [p] => {
            p.source_type.eq_ignore_ascii_case("m")
                && p.expression.as_deref().is_some_and(entered::is_entered)
        }
        _ => false,
    }
}

#[cfg(test)]
#[path = "get_data_cloud_tests.rs"]
mod cloud_tests;
