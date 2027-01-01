//! Get data and Enter data (G58, G59): the Navigator's read of a local source
//! (`source.navigate`), its Load of the checked items as one edit (`source.load`), and typed-in
//! tables (`table.enter_data`, read back by `table.entered_data`), docs/dev/mcp.md "Get data".
//!
//! The queries come from `bicraft_data::m::navigate` and `bicraft_data::m::entered`; the tables
//! are made by `table.import`'s code (`pbix_struct::import`), so they get the same columns,
//! partitions and Desktop defaults.

use bicraft_model::NameCase;
use std::path::{Path, PathBuf};

use bicraft_data::Doubt;
use bicraft_data::m::entered::{self, Cell, EnteredType};
use bicraft_data::m::navigate::{FabricItem, Listed, NavKind, NavOptions};
use bicraft_data::{Culture, Limits, SourceOptions};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Most tables one `source.load` makes.
const MAX_LOAD: usize = 100;
/// Longest query `source.load` takes, in bytes.
const MAX_QUERY: usize = 1 << 20;

/// What a Navigator lists, as `source.navigate` answers it.
pub(crate) fn item_rows(items: Vec<bicraft_data::m::navigate::NavItem>) -> Vec<Value> {
    items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect()
}

/// The options a navigation query is evaluated with: the connector `kind` of the session, and the
/// culture.
pub(crate) fn connector_opts(s: &Session, kind: &str) -> Result<SourceOptions, String> {
    let (connectors, _) = crate::refresh::connectors(s, &[kind.to_string()], None)?;
    Ok(SourceOptions {
        limits: Limits::default(),
        culture: Some(culture_name(s)),
        connectors,
        ..SourceOptions::default()
    })
}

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

/// Where the columns of a text file start, when `delimiter` is a list of places in place of a sign: `0, 4, 12`,
/// counted from 0.
fn starts(p: &Value) -> Result<Option<Vec<usize>>, String> {
    const MOST: usize = 1_000;
    let listed = match p.get("delimiter") {
        Some(Value::Array(a)) => a.iter().map(Value::to_string).collect::<Vec<_>>(),
        Some(Value::String(t)) if t.contains(',') && t.contains(|c: char| c.is_ascii_digit()) => {
            t.split(',').map(str::to_string).collect()
        }
        _ => return Ok(None),
    };
    let mut out: Vec<usize> = Vec::with_capacity(listed.len() + 1);
    for t in &listed {
        let n = t.trim().parse::<usize>().ok().filter(|n| *n <= 1 << 20);
        match n {
            Some(n) if out.last().is_none_or(|last| n > *last) => out.push(n),
            _ => {
                return Err(
                    "`delimiter`: the places where columns start are numbers that grow (e.g. 0, 4, 12)"
                        .into(),
                );
            }
        }
    }
    if out.first() != Some(&0) {
        out.insert(0, 0);
    }
    match out.len() {
        2..=MOST => Ok(Some(out)),
        _ => Err(format!("`delimiter`: 2 to {MOST} columns are read")),
    }
}

/// How `source.navigate` reads texts: `delimiter`, `encoding`, `culture` and `detect_types`.
pub(crate) fn nav_options(p: &Value) -> Result<NavOptions, String> {
    let culture = match opt_str(p, "culture")?.map(str::trim) {
        None | Some("") => None,
        Some(c) => match bicraft_locale::Locale::find(c).filter(|l| !l.is_invariant()) {
            Some(_) => Some(c.to_string()),
            None => {
                return Err(format!(
                    "`culture`: `{c}` is not a culture BIcraft knows (e.g. fr-FR)"
                ));
            }
        },
    };
    let starts = starts(p)?;
    Ok(NavOptions {
        delimiter: if starts.is_some() { None } else { delimiter(p)? },
        starts,
        no_types: !opt_bool(p, "detect_types")?.unwrap_or(true),
        culture,
        code_page: code_page(p)?,
        pages: pages(p)?,
    })
}

/// The pages of a PDF file that `pages` asks for: `3`, `3-7`, or `3-` to the end.
fn pages(p: &Value) -> Result<Option<(u32, Option<u32>)>, String> {
    let given = match p.get("pages") {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v.as_str().map_or_else(|| v.to_string(), str::to_string),
    };
    let given = given.trim();
    let page = |t: &str| t.trim().parse::<u32>().ok().filter(|n| *n > 0);
    let read = match given.split_once('-') {
        None => page(given).map(|n| (n, Some(n))),
        Some((first, "")) => page(first).map(|n| (n, None)),
        Some((first, last)) => page(first).zip(page(last)).map(|(a, b)| (a, Some(b))),
    };
    match read {
        _ if given.is_empty() => Ok(None),
        Some((first, last)) if last.is_none_or(|l| l >= first) => Ok(Some((first, last))),
        _ => Err(format!(
            "`pages`: `{given}` is no page or range of pages (e.g. 3, 3-7 or 3-)"
        )),
    }
}

/// The code page `encoding` names, by number or by name.
pub(crate) fn code_page(p: &Value) -> Result<Option<i64>, String> {
    let name = match p.get("encoding") {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v.as_str().map_or_else(|| v.to_string(), str::to_string),
    };
    let page = bicraft_data::codepage::named(&name).ok_or_else(|| {
        format!(
            "`encoding`: `{name}` is not a code page BIcraft reads (e.g. 65001 or utf-8, 1200 or utf-16, \
             1250, 1252, 932 or shift_jis)"
        )
    })?;
    Ok(Some(page))
}

/// A remark on a column of a text file, as commands answer it.
pub(crate) fn doubt_json(d: &Doubt) -> Value {
    let mut v = json!({
        "column": d.column,
        "kind": d.kind.name(),
        "text": d.text,
        "row": d.row,
        "count": d.count,
        "message": d.message(),
    });
    if !d.also.is_empty() {
        v["also"] = json!(d.also);
    }
    for (key, value) in [("read", &d.read), ("other", &d.other)] {
        if !value.is_empty() {
            v[key] = json!(value);
        }
    }
    v
}

/// What to do with a file of a format BIcraft does not read.
fn unread_file(path: &str) -> Option<&'static str> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "7z" | "rar" | "bz2" | "xz" | "zst" | "tar" | "tgz" => {
            "a compressed file is not read, but for .zip and .gz: extract it, then open the file in it"
        }
        _ => return None,
    })
}

/// The items of `source.navigate`'s answer, each with its error, its `warnings` and, when some texts stand
/// for a missing value, the query that makes them blank (`blank_marks`).
fn items_json(listed: Listed) -> Vec<Value> {
    let mut items: Vec<Value> = listed
        .items
        .into_iter()
        .map(|i| {
            let mut v = json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden});
            if let Some(e) = i.error {
                v["error"] = json!(e);
            }
            v
        })
        .collect();
    for (place, d) in &listed.doubts {
        if let Some(v) = items.get_mut(*place) {
            match v["warnings"].as_array_mut() {
                Some(all) => all.push(doubt_json(d)),
                None => v["warnings"] = json!([doubt_json(d)]),
            }
        }
    }
    for (place, b) in &listed.blanked {
        if let Some(v) = items.get_mut(*place) {
            let left: Vec<Value> = b.doubts.iter().map(doubt_json).collect();
            v["blank_marks"] = json!({"m": b.m, "warnings": left});
        }
    }
    items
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
    // kinds with parameters of their own, each checked by its function
    match opt_str(p, "kind")?.map(str::to_ascii_lowercase).as_deref() {
        Some("business_central") => return navigate_business_central(s, p),
        Some("dynamics_nav") => return navigate_dynamics_nav(s, p, false),
        Some("business_central_onprem") => return navigate_dynamics_nav(s, p, true),
        Some("intune") => return navigate_intune(s, p),
        Some("cognite") => return navigate_cognite(s, p),
        Some("datamarts") => return navigate_datamarts(s, p),
        Some("sdmx") => return navigate_sdmx(s, p),
        Some("outlook_calendar") => return navigate_outlook_calendar(s, p),
        Some("analysisservices") => return crate::xmla::navigate(s, p),
        Some("atscale") => return crate::xmla::atscale_navigate(s, p),
        Some("cosmosdb_v2") => return navigate_cosmosdb_v2(s, p),
        Some("fabric_warehouse") => return navigate_fabric_items(s, p, FabricItem::Warehouse),
        Some("fabric_lakehouse") => return navigate_fabric_items(s, p, FabricItem::Lakehouse),
        Some("fabric_sql") => return navigate_fabric(s, p, false),
        Some("fabric_sql_analytics") => return navigate_fabric(s, p, true),
        Some("synapse_workspace") => return navigate_synapse(s, p),
        Some("amazonathena") => return crate::amazonathena::navigate(s, p),
        Some("onelake") => return navigate_onelake(s, p),
        Some(family @ ("python" | "r")) => return navigate_script(s, p, family),
        _ => {}
    }
    allow(
        p,
        &[
            "path",
            "kind",
            "delimiter",
            "data_root",
            "detect_types",
            "culture",
            "encoding",
            "pages",
            "server",
            "database",
            "query",
            "url",
            "connection",
            "warehouse",
            "role",
            "http_path",
            "protocol",
            "hierarchical",
            "port",
            "encrypted",
            "use_ssl",
            "project",
            "billing_project",
            "audience",
            "use_storage_api",
            "connection_timeout",
            "command_timeout",
            "catalog",
            "account",
            "container",
            "service",
            "reports",
            "api_version",
            "connection_string",
            "scope",
            "subscriptions",
            "management_groups",
            "result_truncated",
            "scope_value",
            "months",
            "start_date",
            "end_date",
            "property",
            "dimensions",
            "measures",
            "script",
            "allow_connectors",
            "domain",
            "dsn",
            "share",
            "search_query",
            "key_column",
            "region",
            "within",
            "workspace",
            "pool",
        ],
    )?;
    let kind = opt_str(p, "kind")?.map(str::to_ascii_lowercase);
    for k in ["script", "allow_connectors"] {
        if p.get(k).is_some() {
            return Err(format!("`{k}` is taken by kind python or r"));
        }
    }
    if kind.as_deref() == Some("activedirectory") {
        return navigate_activedirectory(s, p);
    }
    if p.get("domain").is_some() {
        return Err("`domain` is taken by kind activedirectory".into());
    }
    if p.get("dsn").is_some() {
        return Err("`dsn` is taken by kind amazonathena".into());
    }
    if kind.as_deref() == Some("odbc") {
        return navigate_odbc(s, p);
    }
    if kind.as_deref() == Some("oledb") {
        return navigate_oledb(s, p);
    }
    if p.get("connection_string").is_some() {
        return Err("`connection_string` is taken by kinds odbc and oledb".into());
    }
    if kind.as_deref() == Some("bigquery") {
        return navigate_bigquery(s, p, false);
    }
    if kind.as_deref() == Some("bigquery_entra") {
        return navigate_bigquery(s, p, true);
    }
    for k in [
        "audience",
        "use_storage_api",
        "connection_timeout",
        "command_timeout",
    ] {
        if p.get(k).is_some() {
            return Err(format!("`{k}` is taken by kind bigquery_entra"));
        }
    }
    if kind.as_deref() == Some("googleanalytics") {
        return crate::google_analytics::navigate(s, p);
    }
    for k in ["property", "dimensions", "measures"] {
        if p.get(k).is_some() {
            return Err(format!("`{k}` is taken by kind googleanalytics"));
        }
    }
    if kind.as_deref() == Some("smartsheet") {
        return crate::smartsheet::navigate(s, p);
    }
    for k in ["region", "within"] {
        if p.get(k).is_some() {
            return Err(format!("`{k}` is taken by kind smartsheet"));
        }
    }
    for k in ["workspace", "pool"] {
        if p.get(k).is_some() {
            return Err(format!("`{k}` is taken by kind synapse_workspace"));
        }
    }
    if kind.as_deref() == Some("azurestorage") {
        return navigate_azstorage(s, p);
    }
    if kind.as_deref() == Some("amazons3") {
        return navigate_amazons3(s, p);
    }
    if kind.as_deref() == Some("deltasharing") {
        return navigate_deltasharing(s, p);
    }
    if p.get("share").is_some() {
        return Err("`share` is taken by kind deltasharing".into());
    }
    if kind.as_deref() == Some("fhir") {
        return navigate_fhir(s, p);
    }
    if p.get("search_query").is_some() {
        return Err("`search_query` is taken by kind fhir".into());
    }
    if kind.as_deref() == Some("salesforce") {
        return navigate_salesforce(s, p);
    }
    if kind.as_deref() == Some("costmanagement") {
        return crate::resourcegraph::navigate_cost(s, p);
    }
    for k in ["scope_value", "months", "start_date", "end_date"] {
        if p.get(k).is_some() {
            return Err(format!("`{k}` is taken by kind costmanagement"));
        }
    }
    if kind.as_deref() == Some("resourcegraph") {
        return crate::resourcegraph::navigate(s, p);
    }
    for k in ["scope", "subscriptions", "management_groups", "result_truncated"] {
        if p.get(k).is_some() {
            return Err(format!("`{k}` is taken by kind resourcegraph"));
        }
    }
    for k in ["reports", "api_version"] {
        if p.get(k).is_some() {
            return Err(format!("`{k}` is taken by kind salesforce"));
        }
    }
    for k in ["account", "container", "service"] {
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
    if p.get("hierarchical").is_some() && kind.as_deref() != Some("spark") {
        return Err("`hierarchical` is taken by kind spark or outlook_calendar".into());
    }
    if p.get("encrypted").is_some() && kind.as_deref() != Some("exasol") {
        return Err("`encrypted` is taken by kind exasol".into());
    }
    if kind.as_deref() == Some("elasticsearch") {
        return crate::opensearch::elastic_navigate(s, p);
    }
    if p.get("key_column").is_some() {
        return Err("`key_column` is taken by kind elasticsearch".into());
    }
    if let Some(k @ ("opensearch" | "amazon_opensearch")) = kind.as_deref() {
        return crate::opensearch::navigate(s, p, k == "amazon_opensearch");
    }
    if p.get("use_ssl").is_some() {
        return Err("`use_ssl` is taken by kind opensearch or amazon_opensearch".into());
    }
    if p.get("port").is_some()
        && !matches!(
            kind.as_deref(),
            Some("clickhouse" | "starburst" | "starburst_entra")
        )
    {
        return Err(
            "`port` is taken by kind clickhouse, starburst, starburst_entra, opensearch or amazon_opensearch"
                .into(),
        );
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
    if kind.as_deref() == Some("datavirtuality") {
        return navigate_datavirtuality(s, p);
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
    if kind.as_deref() == Some("singlestore") {
        return navigate_sql(s, p, "mysql", Variant::SingleStore);
    }
    if kind.as_deref() == Some("azure_horizondb") {
        return navigate_sql(s, p, "postgresql", Variant::HorizonDb);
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
    if let Some(kind @ ("kusto" | "kql_database")) = kind.as_deref() {
        return navigate_kusto(s, p, kind == "kql_database");
    }
    if kind.as_deref() == Some("cosmosdb") {
        return navigate_cosmosdb(s, p);
    }
    if kind.as_deref() == Some("dataverse") {
        return navigate_dataverse(s, p);
    }
    if kind.as_deref() == Some("dataverse_legacy") {
        return navigate_cds(s, p);
    }
    if kind.as_deref() == Some("saphana") {
        return navigate_sql(s, p, "saphana", Variant::Plain);
    }
    if kind.as_deref() == Some("oracle") {
        return navigate_sql(s, p, "oracle", Variant::Plain);
    }
    if kind.as_deref() == Some("exasol") {
        return crate::exasol::navigate(s, p);
    }
    if kind.as_deref() == Some("netezza") {
        return crate::netezza::navigate(s, p);
    }
    if kind.as_deref() == Some("starburst") {
        return crate::starburst::navigate(s, p, false);
    }
    if kind.as_deref() == Some("starburst_entra") {
        return crate::starburst::navigate(s, p, true);
    }
    if let Some(flavor) = kind.as_deref().and_then(crate::hive::flavor) {
        return crate::hive::source_navigate(s, p, flavor);
    }
    let sql = kind.as_deref() == Some("sqlserver");
    if sql || p.get("server").is_some() {
        return navigate_sql(s, p, "sqlserver", Variant::Plain);
    }
    match kind.as_deref() {
        Some(k @ ("web" | "odata" | "sharepoint_folder" | "sharepoint_list" | "hdfs" | "googlesheets")) => {
            return navigate_url(s, p, k);
        }
        _ if p.get("url").is_some() => {
            return Err(
                "a `url` is read with kind web, odata, sharepoint_folder, sharepoint_list, hdfs or googlesheets".into(),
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
            format!("unknown `kind` `{k}` (expected excel, csv, json, xml, parquet, access, sqlite, duckdb, pdf, zip or folder)")
        })?,
        None if meta.is_dir() => NavKind::Folder,
        None => NavKind::from_extension(text).ok_or_else(|| match unread_file(text) {
            Some(why) => format!("`{text}`: {why}"),
            None => format!(
                "`{text}`: pass `kind` (excel, csv, json, xml, parquet, access, sqlite, duckdb, pdf, zip or folder); the extension does not say"
            ),
        })?,
    };
    if (kind == NavKind::Folder) != meta.is_dir() {
        return Err(if meta.is_dir() {
            format!("`{text}` is a folder: use kind folder")
        } else {
            format!("`{text}` is a file, not a folder")
        });
    }
    let nav = nav_options(p)?;
    let root = nav_root(s, p, &path, meta.is_dir())?;
    let culture = culture_name(s);
    let opts = SourceOptions {
        limits: Limits::default(),
        file_roots: vec![root.clone()],
        culture: Some(culture),
        ..SourceOptions::default()
    };
    let path_text = path.display().to_string();
    let items = bicraft_data::m::navigate::list(kind, &path_text, &opts, &nav)
        .map_err(|e| crate::datasrc::describe(&e, Some(&root)))?;
    let truncated = items.items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = items_json(items);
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
        for k in [
            "delimiter",
            "data_root",
            "detect_types",
            "culture",
            "encoding",
            "pages",
        ] {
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
    /// `AzureHorizonDB.Database` (the PostgreSQL connector).
    HorizonDb,
    /// `SingleStoreODBC.Contents` (the MySQL connector).
    SingleStore,
}

/// `source.navigate {kind: sqlserver | postgresql | mysql | db2 | informix | saphana | oracle | azure_postgresql |
/// azure_mysql | amazon_redshift | azure_horizondb | singlestore}`: the tables and views of a SQL Server, PostgreSQL, MySQL, IBM
/// Db2, IBM Informix or Amazon Redshift database, or an SAP HANA or Oracle server (no `database`: the user's own) through
/// its connector (network access to the server named;
/// the credentials of the session's `source.credentials`, else of the environment). With
/// [`Variant::Azure`], a PostgreSQL or MySQL server's items are written over the Azure
/// connector's function (`AzurePostgreSQL.Database`, `AzureDatabaseForMySQL.Database`), with
/// [`Variant::Redshift`] over `AmazonRedshift.Database`, with [`Variant::HorizonDb`] over
/// `AzureHorizonDB.Database`, run by the PostgreSQL or MySQL connector over TLS only, and with
/// [`Variant::SingleStore`] over `SingleStoreODBC.Contents`, run by the MySQL connector.
fn navigate_sql(s: &Session, p: &Value, kind: &'static str, variant: Variant) -> Result<Value, String> {
    let what = match (kind, variant) {
        (_, Variant::Redshift) => "Amazon Redshift",
        (_, Variant::HorizonDb) => "Azure HorizonDB",
        (_, Variant::SingleStore) => "SingleStore",
        ("postgresql", Variant::Azure) => "Azure Database for PostgreSQL",
        ("mysql", Variant::Azure) => "Azure Database for MySQL",
        ("postgresql", _) => "PostgreSQL",
        ("mysql", _) => "MySQL",
        ("db2", _) => "Db2",
        ("informix", _) => "Informix",
        ("saphana", _) => "SAP HANA",
        ("oracle", _) => "Oracle",
        _ => "SQL Server",
    };
    if p.get("path").is_some() || p.get("delimiter").is_some() {
        return Err(format!(
            "a {what} source takes `server` and `database`, not `path`"
        ));
    }
    let server = str_param(p, "server")?.trim();
    let database = if matches!(kind, "saphana" | "oracle") {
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
    if variant == Variant::SingleStore && query.is_some() {
        return Err(format!(
            "{what} takes no SQL statement here; run one with Value.NativeQuery on SingleStoreODBC.Contents"
        ));
    }
    if variant == Variant::HorizonDb && query.is_some() {
        return Err(format!(
            "{what} takes no SQL statement: Learn's Azure HorizonDB Database connector has no native query"
        ));
    }
    if variant == Variant::Azure && query.is_some() {
        return Err(format!(
            "{what} takes no SQL statement here; use kind {kind} for a native query"
        ));
    }
    let opts = connector_opts(s, kind)?;
    let items = match (kind, variant) {
        (_, Variant::Redshift) => bicraft_data::m::navigate::amazon_redshift(server, database, &opts),
        (_, Variant::HorizonDb) => {
            bicraft_data::m::navigate::azure_horizondb(server, database, &opts).map(|i| (i, false))
        }
        (_, Variant::SingleStore) => bicraft_data::m::navigate::singlestore(server, database, &opts),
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
        ("oracle", _) => bicraft_data::m::navigate::oracle(server, query, &opts).map(|i| (i, false)),
        _ => bicraft_data::m::navigate::sql_server(server, database, query, &opts).map(|i| (i, false)),
    }
    .map_err(|e| crate::datasrc::describe(&e, None))?;
    let (items, stopped) = items;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    let mut out = json!({
        "kind": match variant {
            Variant::Azure => format!("azure_{kind}"),
            Variant::Redshift => "amazon_redshift".to_string(),
            Variant::HorizonDb => "azure_horizondb".to_string(),
            Variant::SingleStore => "singlestore".to_string(),
            Variant::Plain => kind.to_string(),
        },
        "server": server,
        "database": database,
        "items": items,
        "truncated": truncated,
        "allow_connectors": [kind],
    });
    if matches!(kind, "saphana" | "oracle")
        && let Some(o) = out.as_object_mut()
    {
        o.remove("database");
    }
    Ok(out)
}

/// `source.navigate {kind: synapse_workspace, workspace?, pool?, database?}`: one level of an
/// Azure Synapse Analytics workspace (docs/formats/synapse-workspace.md), listed by its
/// connector. Without `workspace`: the workspaces; with a workspace alone: its SQL pools
/// (`Built-in`, the serverless one, then the dedicated pools, each with its `status`; a dedicated
/// pool not `Online` carries an `error` naming its status); with the `Built-in` pool and no
/// database: the pool's databases; else the tables and views of the database (a dedicated pool's
/// is the pool, the default), each with its `Synapse.Contents()…` query. An entry above the tables
/// has no `m` but a `navigate`: the parameters that list what it holds.
fn navigate_synapse(s: &Session, p: &Value) -> Result<Value, String> {
    use bicraft_sqlserver::synapse::{ONLINE, SERVERLESS};
    allow(p, &["kind", "workspace", "pool", "database"])?;
    let workspace = opt_str(p, "workspace")?.map(str::trim);
    let pool = opt_str(p, "pool")?.map(str::trim);
    let named = opt_str(p, "database")?.map(str::trim);
    if [workspace, pool, named]
        .iter()
        .flatten()
        .any(|t| t.is_empty() || t.chars().count() > 1024)
        || (workspace.is_none() && (pool.is_some() || named.is_some()))
        || (pool.is_none() && named.is_some())
    {
        return Err(format!(
            "`workspace`, `pool` and `database` must name a workspace, a SQL pool of it ({SERVERLESS} for the \
             serverless one) and a database of the pool (1 to 1024 characters each), each only with the ones \
             before it"
        ));
    }
    let opts = connector_opts(s, "synapse")?;
    let mut out = json!({
        "kind": "synapse_workspace",
        "allow_connectors": ["synapse"],
    });
    for (k, v) in [("workspace", workspace), ("pool", pool)] {
        if let Some(v) = v {
            out[k] = json!(v);
        }
    }
    let database = match (workspace, pool) {
        (Some(w), Some(pl)) => match named {
            Some(d) => Some((w, pl, d)),
            None if pl == SERVERLESS => None,
            None => Some((w, pl, pl)),
        },
        _ => None,
    };
    let items: Vec<Value> = if let Some((w, pl, d)) = database {
        out["database"] = json!(d);
        bicraft_data::m::navigate::synapse(w, pl, d, &opts)
            .map_err(|e| crate::datasrc::describe(&e, None))?
            .into_iter()
            .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
            .collect()
    } else {
        let path: Vec<&str> = workspace.into_iter().chain(pool).collect();
        bicraft_data::m::navigate::synapse_level(&path, &opts)
            .map_err(|e| crate::datasrc::describe(&e, None))?
            .into_iter()
            .map(|e| {
                let mut v = json!({"name": &e.name, "kind": &e.kind, "m": "", "hidden": false});
                let mut next = json!({"kind": "synapse_workspace"});
                match (workspace, pool) {
                    (None, _) => next["workspace"] = json!(&e.name),
                    (Some(w), None) => {
                        next["workspace"] = json!(w);
                        next["pool"] = json!(&e.name);
                        v["status"] = json!(&e.status);
                    }
                    (Some(w), Some(pl)) => {
                        next["workspace"] = json!(w);
                        next["pool"] = json!(pl);
                        next["database"] = json!(&e.name);
                    }
                }
                // a paused dedicated pool: nothing is sent to its endpoint
                if !e.status.is_empty() && e.status != ONLINE {
                    v["error"] = json!(format!(
                        "the dedicated SQL pool `{}` is {}, not {ONLINE}: resume it to read its tables",
                        e.name, e.status
                    ));
                } else {
                    v["navigate"] = next;
                }
                v
            })
            .collect()
    };
    out["truncated"] = json!(items.len() >= bicraft_data::m::navigate::MAX_ITEMS);
    out["items"] = json!(items);
    Ok(out)
}

/// `source.navigate {kind: fabric_warehouse | fabric_lakehouse, workspace?, database?}`: one level of what the
/// signed-in account reaches in Microsoft Fabric (docs/formats/fabric.md). Without `workspace`: the workspaces; with a
/// workspace's id: its warehouses or lakehouses, each of which, and each workspace, has a `navigate` to list
/// what it holds; with an item's id as `database`: its tables and views, each with its query.
fn navigate_fabric_items(s: &Session, p: &Value, of: FabricItem) -> Result<Value, String> {
    allow(p, &["kind", "workspace", "database"])?;
    let kind = match of {
        FabricItem::Warehouse => "fabric_warehouse",
        FabricItem::Lakehouse => "fabric_lakehouse",
    };
    let workspace = opt_str(p, "workspace")?.map(str::trim);
    let item = opt_str(p, "database")?.map(str::trim);
    let named = |v: Option<&str>| v.is_none_or(|t| !t.is_empty());
    if !named(workspace) || !named(item) || (workspace.is_none() && item.is_some()) {
        return Err(
            "`workspace` is a workspace id and `database` the id of an item of it (leave both out to list the \
             workspaces)"
                .into(),
        );
    }
    let opts = connector_opts(s, "sqlserver")?;
    let failed = |e: bicraft_data::Error| crate::datasrc::describe(&e, None);
    let items: Vec<Value> = match (workspace, item) {
        (Some(w), Some(i)) => {
            let items = bicraft_data::m::navigate::fabric_tables(of, w, i, &opts).map_err(failed)?;
            item_rows(items)
        }
        _ => {
            let level = bicraft_data::m::navigate::fabric_level(of, workspace, &opts).map_err(failed)?;
            let entry = |(name, id, what): (String, String, String)| {
                let next = match workspace {
                    None => json!({"kind": kind, "workspace": id}),
                    Some(w) => json!({"kind": kind, "workspace": w, "database": id}),
                };
                json!({"name": name, "kind": what, "m": "", "hidden": false, "navigate": next})
            };
            level.into_iter().map(entry).collect()
        }
    };
    let mut out = json!({
        "kind": kind,
        "truncated": items.len() >= bicraft_data::m::navigate::MAX_ITEMS,
        "items": items,
        "allow_connectors": ["sqlserver"],
    });
    for (k, v) in [("workspace", workspace), ("database", item)] {
        if let Some(v) = v {
            out[k] = json!(v);
        }
    }
    Ok(out)
}

/// `source.navigate {kind: fabric_sql, workspace, database}` (a SQL database in Fabric, the
/// workspace and the database by their Fabric REST API ids) or `{kind: fabric_sql_analytics,
/// workspace, database, artifact_type}` (an item's SQL analytics endpoint: the workspace id, the
/// item's name and its type, as `OneLake.SqlAnalytics` takes them): the item's tables and views,
/// each with its query, listed by the SQL Server connector (docs/formats/fabric.md).
fn navigate_fabric(s: &Session, p: &Value, analytics: bool) -> Result<Value, String> {
    let kind = if analytics {
        allow(p, &["kind", "workspace", "database", "artifact_type"])?;
        "fabric_sql_analytics"
    } else {
        allow(p, &["kind", "workspace", "database"])?;
        "fabric_sql"
    };
    let workspace = str_param(p, "workspace")?.trim();
    let database = str_param(p, "database")?.trim();
    let artifact = if analytics {
        Some(str_param(p, "artifact_type")?.trim())
    } else {
        None
    };
    if workspace.is_empty() || database.is_empty() || artifact.is_some_and(str::is_empty) {
        return Err(if analytics {
            "`workspace`, `database` and `artifact_type` must name a workspace id, an item and its type \
             (Lakehouse or Warehouse)"
                .into()
        } else {
            "`workspace` and `database` must name a workspace id and a SQL database id".into()
        });
    }
    let opts = connector_opts(s, "sqlserver")?;
    let items = match artifact {
        Some(a) => bicraft_data::m::navigate::fabric_sql_analytics(workspace, database, a, &opts),
        None => bicraft_data::m::navigate::fabric_sql(workspace, database, &opts),
    }
    .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    let mut out = json!({
        "kind": kind,
        "workspace": workspace,
        "database": database,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["sqlserver"],
    });
    if let (Some(a), Some(o)) = (artifact, out.as_object_mut()) {
        o.insert("artifact_type".into(), json!(a));
    }
    Ok(out)
}

/// `source.navigate {kind: odbc, connection_string, query?}`: the tables and views of a database
/// an ODBC connection string reaches through a driver BIcraft stands in for
/// (docs/formats/odbc.md), listed by that connector, each item's `m` an
/// `Odbc.DataSource(connection_string){[Schema, Item]}[Data]` query, or for a node navigated by
/// `Name` and `Kind` (Snowflake, Databricks, ClickHouse, MariaDB, Exasol, …) one
/// `{[Name, Kind]}[Data]` step per level (with `query`: one item Query1,
/// `Odbc.Query(connection_string, query)`). A DSN, another driver, a credential in the string, a
/// statement the driver's connector does not run or a SQLite or DuckDB file (kind sqlite, duckdb) is refused.
fn navigate_odbc(s: &Session, p: &Value) -> Result<Value, String> {
    for k in ["path", "server", "database", "delimiter", "url"] {
        if p.get(k).is_some() {
            return Err(format!(
                "an ODBC source takes `connection_string` (and `query`), not `{k}`"
            ));
        }
    }
    let connection = str_param(p, "connection_string")?.trim();
    let query = opt_str(p, "query")?.map(str::trim).filter(|q| !q.is_empty());
    if query.is_some_and(|q| q.len() > MAX_NATIVE_QUERY) {
        return Err(format!("the query is longer than {MAX_NATIVE_QUERY} bytes"));
    }
    let pairs = bicraft_data::m::odbc_drivers::parse(connection)?;
    if let Some(f) = bicraft_data::m::sources::odbc_file_of(&pairs) {
        return Err(format!(
            "a {} ODBC connection reads a file: list it with kind {} and its path",
            f.name, f.kind
        ));
    }
    let target = match bicraft_data::m::odbc_drivers::reach(&pairs)? {
        bicraft_data::m::odbc_drivers::Reach::Mapped(t) => t,
        bicraft_data::m::odbc_drivers::Reach::External(why) => return Err(why),
    };
    use bicraft_data::m::odbc_drivers::{Listing, Statement};
    if target.listing == Listing::Unlisted {
        return Err("the ODBC connection string names no database (database=…) to list the tables of".into());
    }
    if let (Some(_), Statement::Refused(why)) = (query, &target.statement) {
        return Err(format!("Odbc.Query: {why}"));
    }
    let database = target.database.clone();
    let opts = connector_opts(s, target.kind)?;
    let (items, truncated) = match (target.listing, query) {
        (Listing::Tree(levels), None) => bicraft_data::m::navigate::odbc_tree(connection, levels, &opts),
        _ => bicraft_data::m::navigate::odbc(connection, query, &opts).map(|items| {
            let truncated = items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
            (items, truncated)
        }),
    }
    .map_err(|e| crate::datasrc::describe(&e, None))?;
    let items = item_rows(items);
    Ok(json!({
        "kind": "odbc",
        "connection_string": connection,
        "credentials": {"kind": target.kind, "server": target.server},
        "database": database,
        "items": items,
        "truncated": truncated,
        "allow_connectors": [target.kind],
    }))
}

/// `source.credentials {kind: odbc, connection_string, user, password?, clear?}`: the sign-in of
/// the database an ODBC connection string reaches (docs/formats/odbc.md), stored as the mapped
/// connector's credentials for its server, the `credentials` {kind, server} that
/// `source.navigate {kind: odbc}` answers.
pub(crate) fn odbc_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "connection_string", "user", "password", "clear"])?;
    let pairs = bicraft_data::m::odbc_drivers::parse(str_param(p, "connection_string")?.trim())?;
    if let Some(f) = bicraft_data::m::sources::odbc_file_of(&pairs) {
        return Err(format!(
            "a {} ODBC connection reads a file: it takes no credentials",
            f.name
        ));
    }
    let target = match bicraft_data::m::odbc_drivers::reach(&pairs)? {
        bicraft_data::m::odbc_drivers::Reach::Mapped(t) => t,
        bicraft_data::m::odbc_drivers::Reach::External(why) => return Err(why),
    };
    if matches!(target.kind, "snowflake" | "databricks") {
        return Err(format!(
            "the {} driver signs in with a token: store it with source.credentials {{kind: {}, server: {}, token}}",
            target.kind, target.kind, target.server
        ));
    }
    let mut mapped = json!({"kind": target.kind, "server": target.server});
    for k in ["user", "password", "clear"] {
        if let Some(v) = p.get(k) {
            mapped[k] = v.clone();
        }
    }
    crate::kept_data::source_credentials(s, &mapped)
}

/// `source.navigate {kind: oledb, connection_string, query?}`: the tables and views of a database
/// an OLE DB connection string reaches through a provider BIcraft stands in for
/// (docs/formats/oledb.md): a SQL Server provider's database as its schemas then their tables
/// (`OleDb.DataSource`'s hierarchical default), the provider for ODBC's as the ODBC mapping lists
/// it (a SQL Server driver's hierarchically too), each item's `m` an
/// `OleDb.DataSource(connection_string)` query with one step per level (with `query`: one item
/// Query1, `OleDb.Query(connection_string, query)`). Another provider, a credential in the
/// string, an Access file (kind access), an Analysis Services endpoint (no Navigator yet) or a
/// SQLite or DuckDB file (kind sqlite, duckdb) is refused.
fn navigate_oledb(s: &Session, p: &Value) -> Result<Value, String> {
    use bicraft_data::m::odbc_drivers::{self as odbc, Family, Listing, Statement};
    use bicraft_data::m::oledb_providers::{self as oledb, Reach};
    for k in ["path", "server", "database", "delimiter", "url"] {
        if p.get(k).is_some() {
            return Err(format!(
                "an OLE DB source takes `connection_string` (and `query`), not `{k}`"
            ));
        }
    }
    let connection = str_param(p, "connection_string")?.trim();
    let query = opt_str(p, "query")?.map(str::trim).filter(|q| !q.is_empty());
    if query.is_some_and(|q| q.len() > MAX_NATIVE_QUERY) {
        return Err(format!("the query is longer than {MAX_NATIVE_QUERY} bytes"));
    }
    let target = match oledb::reach(&oledb::parse(connection)?)? {
        Reach::SqlServer(t) => t,
        Reach::Odbc(pairs) => {
            if let Some(f) = bicraft_data::m::sources::odbc_file_of(&pairs) {
                return Err(format!(
                    "a {} ODBC connection reads a file: list it with kind {} and its path",
                    f.name, f.kind
                ));
            }
            match odbc::reach(&pairs)? {
                odbc::Reach::Mapped(mut t) => {
                    if t.family == Family::SqlServer && t.listing == Listing::Flat {
                        // OleDb.DataSource navigates SQL Server hierarchically by default
                        t.listing = Listing::Tree(&["Schema"]);
                    }
                    t
                }
                odbc::Reach::External(why) => return Err(why),
            }
        }
        Reach::Access(_) => {
            return Err(
                "an Access OLE DB connection reads a file: list it with kind access and its path".into(),
            );
        }
        Reach::AnalysisServices { .. } => {
            return Err(
                "an Analysis Services OLE DB connection is not listed: list the endpoint's cubes with kind \
                 analysisservices and its msmdpump.dll URL, or write OleDb.Query with a statement and preview it \
                 with allow_connectors [\"analysisservices\"]"
                    .into(),
            );
        }
        Reach::External(why) => return Err(why),
    };
    if target.listing == Listing::Unlisted {
        return Err(
            "the OLE DB connection string names no database (Initial Catalog=…) to list the tables of".into(),
        );
    }
    if let (Some(_), Statement::Refused(why)) = (query, &target.statement) {
        return Err(format!("OleDb.Query: {why}"));
    }
    let database = target.database.clone();
    let opts = connector_opts(s, target.kind)?;
    let levels = match target.listing {
        Listing::Tree(levels) => Some(levels),
        _ => None,
    };
    let (items, truncated) = bicraft_data::m::navigate::oledb(connection, query, levels, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let items = item_rows(items);
    Ok(json!({
        "kind": "oledb",
        "connection_string": connection,
        "credentials": {"kind": target.kind, "server": target.server},
        "database": database,
        "items": items,
        "truncated": truncated,
        "allow_connectors": [target.kind],
    }))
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
    let opts = connector_opts(s, "mariadb")?;
    // the database written as given: an argument, or inside the server text
    let (items, stopped) = bicraft_data::m::navigate::mariadb(server, database, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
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
    let opts = connector_opts(s, "clickhouse")?;
    let (items, stopped) = bicraft_data::m::navigate::clickhouse(server, port, database, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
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
/// (with `[BillingProject = …]` when `billing_project` is given). With `entra` (`kind:
/// bigquery_entra {billing_project, project?, audience?, use_storage_api?, connection_timeout?,
/// command_timeout?}`), of `GoogleBigQueryAad.Database(billing_project[, [BYOID_AudienceUri,
/// UseStorageApi, ConnectionTimeout, CommandTimeout]])`, which signs in with the session's
/// Microsoft Entra token.
fn navigate_bigquery(s: &Session, p: &Value, entra: bool) -> Result<Value, String> {
    if entra {
        allow(
            p,
            &[
                "kind",
                "project",
                "billing_project",
                "audience",
                "use_storage_api",
                "connection_timeout",
                "command_timeout",
            ],
        )?;
    } else {
        allow(p, &["kind", "project", "billing_project"])?;
    }
    let name = |k: &str| -> Result<Option<&str>, String> {
        let v = opt_str(p, k)?.map(str::trim).filter(|v| !v.is_empty());
        if v.is_some_and(|v| v.chars().count() > 1024 || v.chars().any(char::is_control)) {
            return Err(format!("`{k}` must be a project id of at most 1024 characters"));
        }
        Ok(v)
    };
    let (project, billing) = (name("project")?, name("billing_project")?);
    let audience = match opt_str(p, "audience")?.map(str::trim).filter(|v| !v.is_empty()) {
        Some(a) => Some(bicraft_bigquery::sts::audience(a)?),
        None => None,
    };
    // the advanced options of Learn's connection dialog, written into the function's record
    let seconds = |k: &str| -> Result<Option<u32>, String> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_u64()
                .filter(|n| (1..=86_400).contains(n))
                .and_then(|n| u32::try_from(n).ok())
                .map(Some)
                .ok_or_else(|| format!("`{k}` must be a whole number of seconds from 1 to 86400")),
        }
    };
    let aad = bicraft_data::m::navigate::BigQueryAadOptions {
        audience: audience.clone(),
        use_storage_api: opt_bool(p, "use_storage_api")?,
        connection_timeout: seconds("connection_timeout")?,
        command_timeout: seconds("command_timeout")?,
    };
    let entra_billing = match (entra, billing) {
        (true, Some(b)) => Some(b),
        (true, None) => {
            return Err(
                "`billing_project` is required by kind bigquery_entra (GoogleBigQueryAad.Database)".into(),
            );
        }
        (false, _) => None,
    };
    let opts = connector_opts(s, "bigquery")?;
    let listed = match entra_billing {
        Some(b) => bicraft_data::m::navigate::bigquery_aad(b, &aad, project, &opts),
        None => bicraft_data::m::navigate::bigquery(billing, project, &opts),
    };
    let (items, stopped) = listed.map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    let mut out = json!({
        "kind": if entra { "bigquery_entra" } else { "bigquery" },
        "server": if entra { bicraft_bigquery::SOURCE_AAD } else { bicraft_bigquery::SOURCE },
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
    if let Some(v) = audience {
        out["audience"] = json!(v);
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
    let opts = connector_opts(s, "sqlserver")?;
    let items = bicraft_data::m::navigate::dataverse(server, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    Ok(json!({
        "kind": "dataverse",
        "server": server,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["sqlserver"],
    }))
}

/// `source.navigate {kind: azurestorage, account, container?, service?: blob | hdinsight} |
/// {kind: azurestorage, url} | {kind: azurestorage, account, service: table}`: an account's
/// containers (each item a container's files, their loadable columns), one container's files as
/// a folder's (its file list and its CSV files appended, `navigate::file_list`), a Data Lake
/// folder's files the same way, or an account's tables (Azure Table Storage), through the Azure
/// Storage connector. `service: hdinsight` writes the same items over `HdInsight.Containers` and
/// `HdInsight.Files` (Azure HDInsight (HDFS)).
fn navigate_azstorage(s: &Session, p: &Value) -> Result<Value, String> {
    use bicraft_data::connect::{Arg, RemoteQuery, RemoteValue};
    use bicraft_data::m::sources::text_literal;
    allow(
        p,
        &[
            "kind",
            "account",
            "url",
            "container",
            "service",
            "delimiter",
            "detect_types",
            "culture",
            "encoding",
        ],
    )?;
    let service = opt_str(p, "service")?.map(str::to_ascii_lowercase);
    let hdinsight = match service.as_deref() {
        None | Some("blob") => false,
        Some("hdinsight") => true,
        Some("table") => {
            if p.get("url").is_some() || p.get("container").is_some() {
                return Err("service table takes `account` only (an account's tables)".into());
            }
            return navigate_az_tables(s, p);
        }
        Some(other) => {
            return Err(format!(
                "unknown `service` `{other}` for Azure Storage (expected blob, table or hdinsight)"
            ));
        }
    };
    let nav = nav_options(p)?;
    let files = |source: String, name: &str| storage_files(s, &source, name, &nav);
    // a Data Lake URL: its files, as a folder's
    if let Some(url) = opt_str(p, "url")?.map(str::trim) {
        if hdinsight {
            return Err("service hdinsight takes `account` (and `container`), not `url`".into());
        }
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
        let source = if hdinsight {
            format!(
                "HdInsight.Files({}, {})",
                text_literal(account),
                text_literal(container)
            )
        } else {
            format!(
                "AzureStorage.Blobs({}){{[Name={}]}}[Data]",
                text_literal(account),
                text_literal(container)
            )
        };
        return Ok(json!({
            "kind": "azurestorage",
            "account": bicraft_azstorage::key(account),
            "service": if hdinsight { "hdinsight" } else { "blob" },
            "container": container,
            "items": files(source, container)?,
            "truncated": false,
            "allow_connectors": ["azurestorage"],
        }));
    }
    // an account: its containers, each item a container's files (the columns that load)
    let function = if hdinsight {
        "HdInsight.Containers"
    } else {
        "AzureStorage.Blobs"
    };
    let connector = crate::azstorage::connector(s)?;
    let mut source = bicraft_data::connect::Connector::open(
        connector.as_ref(),
        function,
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
                "let\n    Source = {function}({}),\n    Container = Source{{[Name={}]}}[Data],\n    \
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
        "service": if hdinsight { "hdinsight" } else { "blob" },
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["azurestorage"],
    }))
}

/// The items of a files table `source` of the Azure Storage connector, as a folder's: its file
/// list and its CSV files appended (`navigate::file_list`).
fn storage_files(s: &Session, source: &str, name: &str, nav: &NavOptions) -> Result<Vec<Value>, String> {
    let opts = connector_opts(s, "azurestorage")?;
    let items = bicraft_data::m::navigate::file_list(source, name, &opts, nav)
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
}

/// `source.navigate {kind: onelake, path, delimiter?, detect_types?}`: the files under a OneLake
/// folder (OneLake Files) as a folder's, over `OneLake.Contents(path)`, through the Azure Storage
/// connector, whose credential for the account `onelake` is a Microsoft Entra token.
fn navigate_onelake(s: &Session, p: &Value) -> Result<Value, String> {
    use bicraft_data::m::sources::text_literal;
    allow(
        p,
        &["kind", "path", "delimiter", "detect_types", "culture", "encoding"],
    )?;
    let path = str_param(p, "path")?.trim();
    let segments = bicraft_azstorage::onelake_path(path)?;
    let name = segments
        .last()
        .ok_or("a OneLake `path` names a workspace and an item")?;
    let nav = nav_options(p)?;
    let source = format!("{}({})", bicraft_azstorage::ONELAKE_FUNCTION, text_literal(path));
    Ok(json!({
        "kind": "onelake",
        "path": path,
        "items": storage_files(s, &source, name, &nav)?,
        "truncated": false,
        "allow_connectors": ["azurestorage"],
    }))
}

/// `source.navigate {kind: amazons3, url?}`: through the Amazon S3 connector, without `url` the
/// access key's buckets, each item a bucket's top folder,
/// `AmazonS3.Storage(){[Name=…]}[Data]`; with a bucket or folder `url`, one item, that folder,
/// `AmazonS3.Storage(url)`. Each item keeps the folder's loadable columns (its folders and files
/// by name, dates and path; `Content` left out, as for an Azure Storage container).
fn navigate_amazons3(s: &Session, p: &Value) -> Result<Value, String> {
    use bicraft_data::connect::{RemoteQuery, RemoteValue};
    use bicraft_data::m::sources::text_literal;
    allow(p, &["kind", "url"])?;
    let url = crate::amazons3::url_param(p)?;
    let select = |of: &str| {
        format!(
            "Table.SelectColumns({of},{})",
            bicraft_data::m::navigate::FOLDER_COLUMNS
        )
    };
    if let Some(u) = url {
        let l = bicraft_amazons3::location(u)?;
        let Some(bucket) = l.bucket else {
            return Err(
                "this `url` names no bucket; leave `url` out to list the access key's buckets, or give a bucket's \
                 https://<bucket>.s3.<region>.amazonaws.com[/folder/]"
                    .into(),
            );
        };
        let name = l
            .prefix
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .filter(|n| !n.is_empty())
            .unwrap_or(&bucket)
            .to_string();
        let m = format!(
            "let\n    Source = {}({}),\n    #\"Removed Other Columns\" = {}\nin\n    #\"Removed Other Columns\"",
            bicraft_amazons3::FUNCTION,
            text_literal(u),
            select("Source")
        );
        return Ok(json!({
            "kind": "amazons3",
            "url": bicraft_amazons3::key(Some(u)),
            "items": [{"name": name, "kind": "Folder", "m": m, "hidden": false}],
            "truncated": false,
            "allow_connectors": ["amazons3"],
        }));
    }
    let connector = crate::amazons3::connector(s)?;
    let mut source =
        bicraft_data::connect::Connector::open(connector.as_ref(), bicraft_amazons3::FUNCTION, &[])
            .map_err(|e| e.message)?;
    // the buckets past the Navigator's first MAX_ITEMS are counted, up to a bound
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
                "let\n    Source = {}(),\n    Bucket = Source{{[Name={}]}}[Data],\n    \
                 #\"Removed Other Columns\" = {}\nin\n    #\"Removed Other Columns\"",
                bicraft_amazons3::FUNCTION,
                text_literal(n),
                select("Bucket")
            );
            json!({"name": n, "kind": "Folder", "m": m, "hidden": false})
        })
        .collect();
    Ok(json!({
        "kind": "amazons3",
        "url": bicraft_amazons3::SOURCE,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["amazons3"],
    }))
}

/// `source.navigate {kind: azurestorage, account, service: table}`: an account's tables (Azure
/// Table Storage), each item its entities, `AzureStorage.Tables(account){[Name=…]}[Data]`
/// (`PartitionKey`, `RowKey`, `Timestamp`, and `Content`, the record of the other properties).
fn navigate_az_tables(s: &Session, p: &Value) -> Result<Value, String> {
    use bicraft_data::connect::{Arg, RemoteQuery, RemoteValue};
    use bicraft_data::m::sources::text_literal;
    let account = crate::azstorage::account_param(p)?.trim();
    let connector = crate::azstorage::connector(s)?;
    let mut source = bicraft_data::connect::Connector::open(
        connector.as_ref(),
        "AzureStorage.Tables",
        &[Arg::Text(account.to_string())],
    )
    .map_err(|e| e.message)?;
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
                "let\n    Source = AzureStorage.Tables({}),\n    Data = Source{{[Name={}]}}[Data]\nin\n    Data",
                text_literal(account),
                text_literal(n)
            );
            json!({"name": n, "kind": "Table", "m": m, "hidden": false})
        })
        .collect();
    Ok(json!({
        "kind": "azurestorage",
        "account": bicraft_azstorage::key(account),
        "service": "table",
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["azurestorage"],
    }))
}

/// The evaluation options of a Navigator listing through the OData connector.
fn odata_listing(s: &Session) -> Result<SourceOptions, String> {
    let (connectors, _) = crate::refresh::connectors(s, &["odata".to_string()], None)?;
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
    let items = item_rows(items);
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
    let items = item_rows(items);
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

/// `source.navigate {kind: outlook_calendar, hierarchical?, column_view?}`: the signed-in user's
/// Outlook calendars through the OData connector (Microsoft Entra sign-in to Microsoft Graph
/// only), each item's `m` the navigation query of `MicrosoftGraphCalendar.Contents(…)`; with
/// `hierarchical: false`, one `Events` item, the call itself (docs/formats/outlook.md).
fn navigate_outlook_calendar(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "hierarchical", "column_view"])?;
    let hierarchical = opt_bool(p, "hierarchical")?.unwrap_or(true);
    let all_columns = match opt_str(p, "column_view")? {
        None | Some("Basic") => false,
        Some("All") => true,
        Some(_) => return Err("`column_view` must be \"Basic\" or \"All\"".into()),
    };
    let items = bicraft_data::m::navigate::outlook_calendar(hierarchical, all_columns, &odata_listing(s)?)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    Ok(json!({
        "kind": "outlook_calendar",
        "source": bicraft_data::m::sources::MICROSOFT_GRAPH,
        "hierarchical": hierarchical,
        "column_view": if all_columns { "All" } else { "Basic" },
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["odata"],
    }))
}

/// `source.navigate {kind: dynamics_nav, url, company}`: the OData web services a Dynamics NAV
/// or Business Central on-premises server instance publishes for a company, through the OData
/// connector (Basic credential only), each item's `m` the navigation query of
/// `DynamicsNav.Contents(url, company)`; with `on_premises` (`kind: business_central_onprem`),
/// of `Dynamics365BusinessCentralOnPremises.Contents(url, company)` (docs/formats/dynamics.md).
fn navigate_dynamics_nav(s: &Session, p: &Value, on_premises: bool) -> Result<Value, String> {
    allow(p, &["kind", "url", "company"])?;
    let url = str_param(p, "url")?.trim();
    let company = str_param(p, "company")?.trim();
    bicraft_webdata::http::check_url(url).map_err(|e| e.message)?;
    if url.len() > MAX_URL {
        return Err(format!("`url` is longer than {MAX_URL} bytes"));
    }
    if company.is_empty() || company.len() > 1024 {
        return Err("`company` must be 1 to 1024 bytes".into());
    }
    let opts = odata_listing(s)?;
    let items = if on_premises {
        bicraft_data::m::navigate::bc_on_premises(url, company, &opts)
    } else {
        bicraft_data::m::navigate::dynamics_nav(url, company, &opts)
    }
    .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    Ok(json!({
        "kind": if on_premises { "business_central_onprem" } else { "dynamics_nav" },
        "url": url,
        "company": company,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["odata"],
    }))
}

/// `source.navigate {kind: intune, url, max_history_days?}`: the entity collections of the
/// Intune Data Warehouse's OData feed through the OData connector (Microsoft Entra sign-in
/// only), each item's `m` the navigation query of `IntuneV2.Contents(url[, [maxHistoryDays]])`
/// (docs/formats/intune.md).
fn navigate_intune(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url", "max_history_days"])?;
    let url = str_param(p, "url")?.trim();
    bicraft_webdata::http::check_url(url).map_err(|e| e.message)?;
    if url.len() > MAX_URL {
        return Err(format!("`url` is longer than {MAX_URL} bytes"));
    }
    let days = match p.get("max_history_days") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| matches!(n, 1..=7 | 14 | 30))
                .ok_or("`max_history_days` must be 1, 2, 3, 4, 5, 6, 7, 14 or 30")?,
        ),
    };
    let items = bicraft_data::m::navigate::intune(url, days, &odata_listing(s)?)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    let mut out = json!({
        "kind": "intune",
        "url": url,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["odata"],
    });
    if let Some(d) = days {
        out["max_history_days"] = json!(d);
    }
    Ok(out)
}

/// `source.navigate {kind: cognite, project, environment?}`: the entity sets of a Cognite Data
/// Fusion OData service through the OData connector (Microsoft Entra sign-in only), each item's
/// `m` the navigation query of `Cognite.Contents(project[, environment])`
/// (docs/formats/cognite.md). The connector checks the arguments.
fn navigate_cognite(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "project", "environment"])?;
    let project = str_param(p, "project")?.trim();
    let environment = opt_str(p, "environment")?
        .map(str::trim)
        .filter(|e| !e.is_empty());
    if project.is_empty() {
        return Err("`project` must name a CDF project or a data model URL".into());
    }
    if project.len() > MAX_URL || environment.is_some_and(|e| e.len() > MAX_URL) {
        return Err(format!("`project` and `environment` are at most {MAX_URL} bytes"));
    }
    let items = bicraft_data::m::navigate::cognite(project, environment, &odata_listing(s)?)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    let mut out = json!({
        "kind": "cognite",
        "project": project,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["odata"],
    });
    if let Some(e) = environment {
        out["environment"] = json!(e);
    }
    Ok(out)
}

/// `source.navigate {kind: datamarts, server}`: the tables and views of each database of a Power
/// BI datamart's TDS endpoint, listed by the SQL Server connector with a Microsoft Entra token
/// only, each item's `m` the navigation query of `PowerBI.Datamarts(server)`
/// (docs/formats/fabric.md, *Power BI datamarts*).
fn navigate_datamarts(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server"])?;
    let server = str_param(p, "server")?.trim();
    if server.is_empty() {
        return Err("`server` must name a datamart's TDS endpoint".into());
    }
    let opts = connector_opts(s, "sqlserver")?;
    let (items, truncated) = bicraft_data::m::navigate::datamarts(server, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let items = item_rows(items);
    Ok(json!({
        "kind": "datamarts",
        "server": server,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["sqlserver"],
    }))
}

/// `source.navigate {kind: sdmx, url, option, language?}`: an SDMX data query, whose
/// `SDMX.Contents(url, option[, language])` call is a table (no Navigator, docs/formats/sdmx.md):
/// one item, named after the URL's dataflow, read once so a refused URL or answer fails here, as
/// a Web URL or an Azure Resource Graph query does. The connector checks the arguments first.
fn navigate_sdmx(s: &Session, p: &Value) -> Result<Value, String> {
    use bicraft_data::connect::Arg;
    allow(p, &["kind", "url", "option", "language"])?;
    let url = str_param(p, "url")?.trim();
    let option = str_param(p, "option")?.trim();
    let language = opt_str(p, "language")?.map(str::trim).filter(|l| !l.is_empty());
    if url.len() > MAX_URL {
        return Err(format!("`url` is at most {MAX_URL} bytes"));
    }
    let mut args = vec![Arg::Text(url.to_string()), Arg::Text(option.to_string())];
    args.extend(language.map(|l| Arg::Text(l.to_string())));
    bicraft_webdata::sdmx::options(&args).map_err(|e| e.message)?;
    let call = std::iter::once(url)
        .chain(std::iter::once(option))
        .chain(language)
        .map(crate::query_preview::m_text)
        .collect::<Vec<_>>()
        .join(", ");
    let m = format!("let\n    Source = SDMX.Contents({call})\nin\n    Source");
    let opts = connector_opts(s, "sdmx")?;
    bicraft_data::m::load_m_with(&m, &opts).map_err(|e| crate::datasrc::describe(&e, None))?;
    let mut out = json!({
        "kind": "sdmx",
        "url": url,
        "option": option,
        "items": [{"name": sdmx_name(url), "kind": "Table", "m": m, "hidden": false}],
        "truncated": false,
        "allow_connectors": ["sdmx"],
    });
    if let Some(l) = language {
        out["language"] = json!(l);
    }
    Ok(out)
}

/// The name of an SDMX data query's table: the dataflow's id in the URL's flow reference
/// (`…/data/SYN,PRICES,1.0/A..` gives `PRICES`; the SDMX 2.1 REST API writes it `agency,id,version`,
/// `agency,id` or `id`), else `Query`.
fn sdmx_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.split('/')
        .skip_while(|seg| *seg != "data")
        .nth(1)
        .and_then(|flow| {
            let parts: Vec<&str> = flow.split(',').collect();
            parts.get(usize::from(parts.len() > 1)).copied()
        })
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .unwrap_or("Query")
        .to_string()
}

/// `source.navigate {kind: python | r, script, allow_connectors}`: the data frames a Python or R
/// script leaves (docs/formats/scripts.md). The script runs in the user's own interpreter, so
/// only when the caller names its family in `allow_connectors` (the connector refuses server
/// mode).
fn navigate_script(s: &Session, p: &Value, family: &str) -> Result<Value, String> {
    allow(p, &["kind", "script", "allow_connectors"])?;
    let (function, label) = if family == "python" {
        ("Python.Execute", "Python")
    } else {
        ("R.Execute", "R")
    };
    let script = str_param(p, "script")?;
    if script.trim().is_empty() || script.len() > MAX_QUERY {
        return Err(format!("`script` must be 1 to {MAX_QUERY} bytes"));
    }
    let allowed = p
        .get("allow_connectors")
        .and_then(Value::as_array)
        .is_some_and(|a| {
            a.iter()
                .any(|c| c.as_str().is_some_and(|c| c.eq_ignore_ascii_case(family)))
        });
    if !allowed {
        return Err(format!(
            "a {label} script runs in your own {label} interpreter: it runs only with allow_connectors [\"{family}\"]"
        ));
    }
    let opts = connector_opts(s, family)?;
    let items = bicraft_data::m::navigate::script(function, script, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    Ok(json!({
        "kind": family,
        "items": items,
        "truncated": truncated,
        "allow_connectors": [family],
    }))
}

/// `source.navigate {kind: salesforce, url?, reports?, api_version?}`: a Salesforce org's
/// queryable objects by API name (Salesforce Objects), or its reports by name (`reports`:
/// Salesforce Reports), through the Salesforce connector, each item's `m` the navigation query of
/// `Salesforce.Data` or `Salesforce.Reports` at the login URL (production's by default).
fn navigate_salesforce(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url", "reports", "api_version"])?;
    let login = crate::salesforce::login_param(p)?;
    let reports = opt_bool(p, "reports")?.unwrap_or(false);
    let version = opt_str(p, "api_version")?
        .map(str::trim)
        .filter(|v| !v.is_empty());
    if let Some(v) = version {
        let (major, minor) = v.split_once('.').unwrap_or((v, "0"));
        let digits = |t: &str| !t.is_empty() && t.len() <= 3 && t.bytes().all(|b| b.is_ascii_digit());
        if !digits(major) || !digits(minor) {
            return Err(format!(
                "`api_version` must be a version number such as 48.0, not `{v}`"
            ));
        }
    }
    let opts = connector_opts(s, "salesforce")?;
    let (items, stopped) = bicraft_data::m::navigate::salesforce(reports, &login, version, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    Ok(json!({
        "kind": "salesforce",
        "url": login,
        "reports": reports,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["salesforce"],
    }))
}

/// `source.navigate {kind: kusto, server, database?}`: the tables of each database of an Azure
/// Data Explorer cluster (of `database` alone when given) through the Azure Data Explorer
/// connector, each item's `m` the navigation query of `AzureDataExplorer.Contents` (one database)
/// or `AzureDataExplorer.Databases`. The cluster is written as a URL, `https://` added to a bare
/// host.
fn navigate_kusto(s: &Session, p: &Value, fabric: bool) -> Result<Value, String> {
    allow(p, &["kind", "server", "database"])?;
    let text = str_param(p, "server")?.trim();
    bicraft_kusto::cluster(text)?;
    let cluster = if text.contains("://") {
        text.trim_end_matches('/').to_string()
    } else {
        format!("https://{}", bicraft_kusto::key(text))
    };
    let database = opt_str(p, "database")?.map(str::trim).filter(|d| !d.is_empty());
    let opts = connector_opts(s, "kusto")?;
    let listed = match (fabric, database) {
        (false, _) => bicraft_data::m::navigate::kusto(&cluster, database, &opts),
        (true, Some(d)) => bicraft_data::m::navigate::kql_database(&cluster, d, &opts),
        (true, None) => {
            return Err("`database` must name the KQL database that the query URI serves".into());
        }
    };
    let (items, stopped) = listed.map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    let mut out = json!({
        "kind": if fabric { "kql_database" } else { "kusto" },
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

/// `source.navigate {kind: cosmosdb, url, database?}`: the collections of each database of an
/// Azure Cosmos DB account (of `database` alone when given) through the Azure Cosmos DB
/// connector, each item's `m` `DocumentDB.Contents(url, database, collection)`.
fn navigate_cosmosdb(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url", "server", "database"])?;
    let url = crate::cosmosdb::url_param(p)?.trim();
    let database = opt_str(p, "database")?.map(str::trim).filter(|d| !d.is_empty());
    if database.is_some_and(|d| !bicraft_cosmosdb::valid_id(d)) {
        return Err("`database` is an id of 1 to 255 characters without /, \\, ? or #".into());
    }
    let opts = connector_opts(s, "cosmosdb")?;
    let (items, stopped) = bicraft_data::m::navigate::cosmosdb(url, database, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    let mut out = json!({
        "kind": "cosmosdb",
        "url": bicraft_cosmosdb::key(url),
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["cosmosdb"],
    });
    if let (Some(d), Some(o)) = (database, out.as_object_mut()) {
        o.insert("database".into(), json!(d));
    }
    Ok(out)
}

/// `source.navigate {kind: activedirectory, domain}`: the object categories of each domain of
/// the Active Directory forest `domain` names, through the Active Directory connector, each
/// item's `m` `ActiveDirectory.Domains(domain){[Name = d]}[Data]{[Name = category]}[Data]`.
fn navigate_activedirectory(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "domain", "server"])?;
    let domain = crate::activedirectory::domain_param(p)?.trim();
    let opts = connector_opts(s, "activedirectory")?;
    let (items, stopped) = bicraft_data::m::navigate::active_directory(domain, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    Ok(json!({
        "kind": "activedirectory",
        "domain": bicraft_ldap::key(domain),
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["activedirectory"],
    }))
}

/// `source.navigate {kind: cosmosdb_v2, url}`: the containers of each database of an Azure
/// Cosmos DB account through the Azure Cosmos DB connector's v2 function, each item's `m` the
/// navigation query of `CosmosDB.Contents(url)` (docs/formats/cosmosdb.md).
fn navigate_cosmosdb_v2(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url", "server"])?;
    let url = crate::cosmosdb::url_param(p)?.trim();
    let opts = connector_opts(s, "cosmosdb")?;
    let (items, stopped) =
        bicraft_data::m::navigate::cosmosdb_v2(url, &opts).map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    Ok(json!({
        "kind": "cosmosdb_v2",
        "url": bicraft_cosmosdb::key(url),
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["cosmosdb"],
    }))
}

/// `source.navigate {kind: deltasharing, url, share?}`: the tables of each schema of each share
/// of a Delta Sharing server (of `share` alone when given) through the Delta Sharing connector,
/// each item's `m` the navigation query of `DeltaSharing.Contents(url)` (docs/formats/delta-sharing.md).
fn navigate_deltasharing(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url", "share"])?;
    let url = crate::deltasharing::url_param(p)?;
    let share = opt_str(p, "share")?.map(str::trim).filter(|d| !d.is_empty());
    if share.is_some_and(|d| d.chars().count() > 255 || d.chars().any(char::is_control)) {
        return Err("`share` must be a share name of at most 255 characters".into());
    }
    let opts = connector_opts(s, "deltasharing")?;
    let (items, stopped) = bicraft_data::m::navigate::delta_sharing(url, share, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    let mut out = json!({
        "kind": "deltasharing",
        "url": bicraft_deltasharing::key(url),
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["deltasharing"],
    });
    if let (Some(d), Some(o)) = (share, out.as_object_mut()) {
        o.insert("share".into(), json!(d));
    }
    Ok(out)
}

/// `source.navigate {kind: fhir, url, search_query?}`: the resource types of a FHIR server (the
/// searched type alone with a search query) through the FHIR connector, each item's `m` the
/// navigation query of `Fhir.Contents(url, search_query)` (docs/formats/fhir.md).
fn navigate_fhir(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url", "search_query"])?;
    let url = crate::fhir::url_param(p)?;
    let search = opt_str(p, "search_query")?
        .map(str::trim)
        .filter(|q| !q.is_empty());
    if let Some(q) = search {
        bicraft_fhir::search_query(q).map_err(|m| format!("`search_query`: {m}"))?;
    }
    let opts = connector_opts(s, "fhir")?;
    let (items, stopped) = bicraft_data::m::navigate::fhir(url, search, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    let mut out = json!({
        "kind": "fhir",
        "url": bicraft_fhir::key(url),
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["fhir"],
    });
    if let (Some(q), Some(o)) = (search, out.as_object_mut()) {
        o.insert("search_query".into(), json!(q));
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
    let opts = connector_opts(s, "vertica")?;
    let (items, stopped) = bicraft_data::m::navigate::vertica(server, database, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    Ok(json!({
        "kind": "vertica",
        "server": server,
        "database": database,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["vertica"],
    }))
}

/// `source.navigate {kind: datavirtuality, server, database}`: the tables and views of a Data
/// Virtuality virtual database through the Data Virtuality connector, by schema, each item's `m`
/// the navigation query of `DataVirtuality.Database`.
fn navigate_datavirtuality(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "database"])?;
    let server = str_param(p, "server")?.trim();
    bicraft_postgres::server::parse_datavirtuality(server)?;
    let database = str_param(p, "database")?.trim();
    if database.is_empty() {
        return Err("`database` must name a Data Virtuality virtual database".into());
    }
    let opts = connector_opts(s, "datavirtuality")?;
    let (items, stopped) = bicraft_data::m::navigate::datavirtuality(server, database, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = item_rows(items);
    Ok(json!({
        "kind": "datavirtuality",
        "server": server,
        "database": database,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["datavirtuality"],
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
    let opts = connector_opts(s, kind)?;
    let (items, stopped) = if snow {
        bicraft_data::m::navigate::snowflake(server, second, role, database, &opts)
    } else {
        bicraft_data::m::navigate::databricks(server, second, database, &opts)
    }
    .map_err(|e| crate::datasrc::describe(&e, None))?;
    let items = item_rows(items);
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
    if kind == "googlesheets" {
        bicraft_webdata::google_sheets::spreadsheet_id(url).map_err(|e| e.message)?;
    }
    let family = if kind.starts_with("sharepoint") {
        "sharepoint"
    } else {
        kind
    };
    let opts = connector_opts(s, family)?;
    let nav = nav_options(p)?;
    let items = if kind == "web" {
        bicraft_data::m::navigate::web_list(url, &opts, &nav)
    } else if kind == "sharepoint_folder" {
        bicraft_data::m::navigate::sharepoint_folder(url, &opts, &nav).map(Listed::from)
    } else if kind == "sharepoint_list" {
        bicraft_data::m::navigate::sharepoint_list(url, &opts).map(Listed::from)
    } else if kind == "hdfs" {
        bicraft_data::m::navigate::hdfs_folder(url, &opts, &nav).map(Listed::from)
    } else if kind == "googlesheets" {
        bicraft_data::m::navigate::google_sheets(url, &opts, &nav).map(Listed::from)
    } else {
        if p.get("delimiter").is_some() {
            return Err("an OData feed takes no `delimiter`".into());
        }
        bicraft_data::m::navigate::odata(url, &opts).map(Listed::from)
    }
    .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = items.items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = items_json(items);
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
    allow(
        p,
        &[
            "tables",
            "data_root",
            "allow_connectors",
            "external_links",
            "expand_records",
        ],
    )?;
    let expand = opt_bool(p, "expand_records")?.unwrap_or(false);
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
        for k in ["data_root", "allow_connectors", "external_links"] {
            if let Some(v) = p.get(k) {
                c[k] = v.clone();
            }
        }
        if expand {
            let m = crate::query_expand::records_expanded(s, &c)
                .map_err(|e| format!("table `{name}`: its records: {e}"))?;
            c["m"] = json!(m);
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
                "columns[{i}]: unknown type `{t}` (expected auto, {})",
                EnteredType::ALL.map(EnteredType::name).join(", ")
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
    let model = crate::commands::model(s)?;
    let t = model
        .tables
        .iter()
        .find(|t| t.name.same_name(name))
        .ok_or_else(|| crate::not_found::table(model, name))?;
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
