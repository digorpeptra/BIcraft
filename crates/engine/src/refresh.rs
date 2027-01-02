//! `model.refresh` (gap G21): bicraft refreshes an open PBIP project's import tables itself,
//! with the connectors the caller explicitly allows (Databricks), and keeps the rows in its own
//! data snapshot next to the project, `<Name>.SemanticModel/.pbi/bicraft-data.bin`
//! (`bicraft_data::store`), which the DAX evaluator (`dax.evaluate`, `report.render`, the
//! viewer) then reads.
//!
//! - M partitions run in bicraft's Power Query evaluator with the allowed connectors and the
//!   refresh's start time as the UTC clock; files only under `data_root`. A table whose query
//!   fails with an M error is listed with the context of where it starts (G124,
//!   `m_error_context`), after the query's own message.
//! - Calculated tables and calculated columns are evaluated by bicraft's DAX evaluator over the
//!   refreshed tables, in passes (they may depend on each other); one bicraft cannot evaluate is
//!   listed in `not_computed` and stays unavailable.
//! - Nothing is written unless every requested import table loads. A refresh of some tables
//!   keeps the other tables of the previous snapshot that still match the model.
//! - `.pbi/cache.abf` is never written or copied here. Which tables the session reads from the snapshot, and which
//!   from `cache.abf` (Desktop's own refresh), is [`crate::newest_rows`]'s to say, and so which tables a refresh
//!   of some others keeps.
//!
//! Each stored table carries a stable fingerprint of what produced it (partitions, columns,
//! culture, the queries and parameters it references), and the snapshot's notes say what its rows and its
//! computed values depend on (`kept_rows.rs`, `newest_rows.rs`). See `docs/formats/data-sources.md`, *Refresh by BIcraft*.

use bicraft_model::NameCase;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use bicraft_data::connect::Connectors;
use bicraft_data::store::{Snapshot, StoredColumn, StoredTable, checked, fingerprint, read_some};
use bicraft_data::{ColumnData, Limits, TableData};
use bicraft_model::{DataType, SemanticModel, Table};
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use crate::params::{allow, opt_bool};
use crate::refresh_ranges::{Asked, Decision, Job, State};
use crate::refresh_rows::{Loads, Shelf, load_query, load_ranges, rows};
use crate::server_limits::stoppable;
use crate::{Session, Source};

/// File name of the snapshot in the semantic model's `.pbi` folder.
pub const SNAPSHOT_FILE: &str = "bicraft-data.bin";
/// Largest snapshot written and read (and decompressed body): it is read a piece at a time, its rows coded.
pub(crate) const MAX_SNAPSHOT_BYTES: usize = if usize::BITS > 32 { 16 << 30 } else { usize::MAX };
/// Most rows of one refreshed table: those of a `.pbix`'s.
const MAX_ROWS: usize = bicraft_pbix::structural::MAX_ROWS;
/// Passes over calculated tables and columns.
const MAX_PASSES: usize = 16;
/// Connector families `allow_connectors` accepts.
pub const CONNECTORS: &[&str] = &[
    "databricks",
    "snowflake",
    "sqlserver",
    "synapse",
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
    "activedirectory",
    "amazons3",
    "amazonathena",
    "deltasharing",
    "fhir",
    "exasol",
    "netezza",
    "oracle",
    "bigquery",
    "salesforce",
    "starburst",
    "opensearch",
    "elasticsearch",
    "spark",
    "impala",
    "hivellap",
    "azurehivellap",
    "web",
    "odata",
    "sharepoint",
    "hdfs",
    "googlesheets",
    "googleanalytics",
    "smartsheet",
    "sdmx",
    "python",
    "r",
];

/// The failures of a refresh as one text: the advice several tables share is said once, after them.
pub(crate) fn said_once(failures: &[String]) -> String {
    const ADVICE: &str = "; this query reads local files: ";
    let advice: Vec<&str> = failures
        .iter()
        .filter_map(|f| f.split_once(ADVICE).map(|(_, a)| a))
        .collect();
    match advice.as_slice() {
        [first, _, ..] if advice.iter().all(|a| a == first) => {
            let said: Vec<&str> = failures
                .iter()
                .map(|f| f.split_once(ADVICE).map_or(f.as_str(), |(what, _)| what))
                .collect();
            format!("{}; these queries read local files: {first}", said.join("; "))
        }
        _ => failures.join("; "),
    }
}

/// The `allow_connectors` family that runs M function `function`. Scripts (`Python.Execute`,
/// `R.Execute`) have none on purpose: callers allow the families this finds on their own (the
/// Power Query editor, DirectQuery previews), and a script runs only when its caller names
/// `python` or `r` itself (`scripting.rs`).
pub(crate) fn family_of(function: &str) -> Option<&'static str> {
    Some(match function {
        "DatabricksMultiCloud.Catalogs" | "Databricks.Catalogs" => "databricks",
        "Snowflake.Databases" => "snowflake",
        "Sql.Database"
        | "Sql.Databases"
        | "CommonDataService.Database"
        | "Fabric.Warehouse"
        | "Lakehouse.Contents"
        | "FabricSql.Contents"
        | "OneLake.SqlAnalytics"
        | "PowerBI.Datamarts" => "sqlserver",
        "PostgreSQL.Database"
        | "AzurePostgreSQL.Database"
        | "AmazonRedshift.Database"
        | "AzureHorizonDB.Database" => "postgresql",
        "MySQL.Database" | "AzureDatabaseForMySQL.Database" | "SingleStoreODBC.Contents" => "mysql",
        "MariaDB.Contents" => "mariadb",
        "Vertica.Database" => "vertica",
        "DataVirtuality.Database" => "datavirtuality",
        "DB2.Database" => "db2",
        "Informix.Database" => "informix",
        "SapHana.Database" => "saphana",
        "ClickHouse.Database" => "clickhouse",
        "AzureDataExplorer.Contents"
        | "AzureDataExplorer.Databases"
        | "Kusto.Contents"
        | "Kusto.Databases"
        | "AzureDataExplorer.KqlDatabase" => "kusto",
        "AnalysisServices.Database" | "AnalysisServices.Databases" => "analysisservices",
        "AtScale.Cubes" => "atscale",
        "AzureStorage.Blobs"
        | "AzureStorage.BlobContents"
        | "AzureStorage.DataLake"
        | "AzureStorage.DataLakeContents"
        | "AzureStorage.Tables"
        | "HdInsight.Containers"
        | "HdInsight.Contents"
        | "HdInsight.Files"
        | "OneLake.Contents" => "azurestorage",
        "DocumentDB.Contents" | "CosmosDB.Contents" => "cosmosdb",
        "Synapse.Contents" => "synapse",
        "AzureResourceGraph.Query" => "resourcegraph",
        "AzureCostManagement.Tables" => "costmanagement",
        "ActiveDirectory.Domains" => "activedirectory",
        "AmazonS3.Storage" => "amazons3",
        "AmazonAthena.Databases" => "amazonathena",
        "DeltaSharing.Contents" => "deltasharing",
        "Fhir.Contents" => "fhir",
        "Exasol.Database" => "exasol",
        "Netezza.Database" => "netezza",
        "Oracle.Database" => "oracle",
        "GoogleBigQuery.Database" | "GoogleBigQueryAad.Database" => "bigquery",
        "Salesforce.Data" | "Salesforce.Reports" => "salesforce",
        "StarburstPresto.Contents" | "StarburstAad.Contents" => "starburst",
        "OpenSearchProject.Contents" | "AmazonOpenSearchService.Contents" => "opensearch",
        "ElasticSearch.Database" => "elasticsearch",
        "ApacheSpark.Tables" => "spark",
        "Impala.Database" => "impala",
        "ApacheHiveLLAP.Database" => "hivellap",
        "AzureHiveLLAP.Database" => "azurehivellap",
        "Web.Contents" => "web",
        "OData.Feed"
        | "Cds.Entities"
        | "Dynamics365BusinessCentral.ApiContentsWithOptions"
        | "DynamicsNav.Contents"
        | "Dynamics365BusinessCentralOnPremises.Contents"
        | "IntuneV2.Contents"
        | "MicrosoftGraphCalendar.Contents"
        | "Cognite.Contents" => "odata",
        "SharePoint.Files" | "SharePoint.Contents" | "SharePoint.Tables" => "sharepoint",
        "Hdfs.Files" | "Hdfs.Contents" => "hdfs",
        "GoogleSheets.Contents" => "googlesheets",
        "GoogleAnalytics.Accounts" => "googleanalytics",
        "SmartsheetGlobal.Contents" | "SmartsheetGlobal.Query" => "smartsheet",
        "SDMX.Contents" => "sdmx",
        _ => return None,
    })
}

/// Where the Databricks token comes from (`model.refresh` with `allow_connectors:
/// ["databricks"]`). A token `source.credentials {kind: databricks}` keeps for the workspace host
/// comes first (`cloud_tokens.rs`). `None` in the session: the environment variable
/// `BICRAFT_DATABRICKS_TOKEN`. The CLI adds a masked console prompt when it is unset.
#[derive(Clone)]
pub struct TokenSource(pub bicraft_databricks::TokenProvider);

impl std::fmt::Debug for TokenSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TokenSource(..)")
    }
}

/// The token of the environment variable, else why there is none.
pub fn token_from_env() -> Result<bicraft_databricks::Token, String> {
    bicraft_databricks::Token::from_env(bicraft_databricks::TOKEN_ENV).ok_or_else(|| {
        format!(
            "no Databricks token: set the environment variable {} (a personal access token) in the \
             shell that runs bicraft; it is read at refresh time and never stored",
            bicraft_databricks::TOKEN_ENV
        )
    })
}

/// Where the Snowflake token comes from (`model.refresh` with `allow_connectors:
/// ["snowflake"]`). A token `source.credentials {kind: snowflake}` keeps for the account host
/// comes first (`cloud_tokens.rs`). `None` in the session: [`bicraft_snowflake::token_from_env`]
/// (`BICRAFT_SNOWFLAKE_TOKEN`, else the file `BICRAFT_SNOWFLAKE_TOKEN_FILE` names). The CLI adds a
/// masked console prompt when neither is set.
#[derive(Clone)]
pub struct SnowflakeTokenSource(pub bicraft_snowflake::TokenProvider);

impl std::fmt::Debug for SnowflakeTokenSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SnowflakeTokenSource(..)")
    }
}

/// The connectors whose statements a refresh reports (each table's `statements`).
#[derive(Default)]
pub(crate) struct StatementLogs {
    databricks: Option<Arc<bicraft_databricks::DatabricksConnector>>,
    snowflake: Option<Arc<bicraft_snowflake::SnowflakeConnector>>,
}

impl StatementLogs {
    /// Whether a connector logs its statements.
    pub(crate) fn tracks(&self) -> bool {
        self.databricks.is_some() || self.snowflake.is_some()
    }

    /// The statements run since the last call (and clears them).
    pub(crate) fn take(&self) -> Vec<Value> {
        let entry = |host: String, sql: String, rows: usize, ms: u64| json!({"host": host, "sql": sql, "rows": rows, "ms": ms});
        let mut out: Vec<Value> = Vec::new();
        if let Some(c) = &self.databricks {
            out.extend(
                c.take_log()
                    .into_iter()
                    .map(|e| entry(e.host, e.sql, e.rows, e.millis)),
            );
        }
        if let Some(c) = &self.snowflake {
            out.extend(
                c.take_log()
                    .into_iter()
                    .map(|e| entry(e.host, e.sql, e.rows, e.millis)),
            );
        }
        out
    }
}

/// A test warehouse: requests for `host` go to the loopback `base`, with `settings`.
#[cfg(any(test, feature = "fake-endpoints"))]
#[derive(Debug, Clone)]
pub(crate) struct TestEndpoint {
    pub host: String,
    pub base: String,
    pub settings: bicraft_databricks::Settings,
}

/// The snapshot file of an open project.
pub(crate) fn snapshot_path(project: &bicraft_pbip::Project) -> Option<PathBuf> {
    project
        .semantic_model
        .as_ref()
        .map(|d| d.join(".pbi").join(SNAPSHOT_FILE))
}

/// The snapshot file to read: [`snapshot_path`] when it exists.
pub(crate) fn readable_snapshot_path(project: &bicraft_pbip::Project) -> Option<PathBuf> {
    snapshot_path(project).filter(|p| p.is_file())
}

fn modified(p: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(p).ok()?.modified().ok()
}

/// A snapshot the session reads.
#[derive(Debug)]
pub(crate) struct OwnData {
    pub snapshot: Snapshot,
    /// Its file.
    path: PathBuf,
}

/// The snapshot note with the refresh time of the tables whose rows are older than the snapshot's
/// own `refreshed_at`: `{table: ISO time}`.
pub(crate) const OLDER_NOTE: &str = "older_tables";
/// The longest such note written (a snapshot's reader takes texts up to 1 MiB).
pub(crate) const MAX_NOTE_BYTES: usize = 512 * 1024;

/// When the rows of a snapshot's tables were read from their sources.
pub(crate) struct TableTimes<'a> {
    all: &'a str,
    older: Value,
}

impl<'a> TableTimes<'a> {
    pub(crate) fn of(snap: &'a Snapshot) -> Self {
        Self::new(&snap.refreshed_at, &snap.notes)
    }

    /// From the refresh time and the notes of a snapshot.
    pub(crate) fn new(refreshed_at: &'a str, notes: &[(String, String)]) -> Self {
        let older = notes
            .iter()
            .find(|(k, _)| k == OLDER_NOTE)
            .and_then(|(_, v)| serde_json::from_str(v).ok());
        Self {
            all: refreshed_at,
            older: older.unwrap_or(Value::Null),
        }
    }

    /// The time of `table`, as ISO text.
    pub(crate) fn get(&self, table: &str) -> &str {
        self.older.get(table).and_then(Value::as_str).unwrap_or(self.all)
    }
}

impl OwnData {
    /// The stored rows of `t`, when they were produced by its current definition.
    pub(crate) fn fresh(&self, model: &SemanticModel, t: &Table) -> Option<&StoredTable> {
        self.snapshot
            .table(&t.name)
            .filter(|st| st.fingerprint == stored_fingerprint(model, t, st.origin == RANGES))
    }

    /// The ranges of `t`'s refresh policy its rows were read by, those of an older definition too.
    pub(crate) fn ranges(&self, t: &Table) -> Option<State> {
        self.ranges_of(&t.name)
    }

    /// The ranges the rows of the snapshot's table `stored` were read by.
    pub(crate) fn ranges_of(&self, stored: &str) -> Option<State> {
        let st = self.snapshot.table(stored).filter(|st| st.origin == RANGES)?;
        State::of(&self.snapshot.notes, &st.name, st.row_count())
    }

    /// The same, with the rows of the tables named so in it, on `shelf` each before the next one is read.
    pub(crate) fn with_rows(&self, tables: &[&str], shelf: &Shelf) -> Result<OwnData, String> {
        let read = &mut |t: &mut StoredTable| shelf.take(&mut t.columns);
        let own = read_file(&self.path, &|name| tables.contains(&name), read, true)?;
        let same = |a: &Snapshot, b: &Snapshot| a.refreshed_at == b.refreshed_at && a.notes == b.notes;
        if !same(&own.snapshot, &self.snapshot) {
            return Err(format!(
                "{} changed while the refresh ran: refresh again",
                self.path.display()
            ));
        }
        Ok(own)
    }
}

/// The project's snapshot file, when it is the data to read (see [`open_snapshot`]).
pub(crate) fn active_snapshot(s: &Session) -> Option<PathBuf> {
    let Some(Source::Project { project, .. }) = &s.source else {
        return None;
    };
    if s.cache_abf.is_some() {
        return None;
    }
    let path = readable_snapshot_path(project)?;
    if let Some(abf) = bicraft_pbip::cache_abf_path(project).filter(|p| p.is_file())
        && let (Some(a), Some(b)) = (modified(&abf), modified(&path))
        && a > b
    {
        return None;
    }
    Some(path)
}

/// The project's snapshot, its rows left in the file, whatever the age of its `.pbi/cache.abf`
/// ([`crate::newest_rows`] says which tables it is read for); `None` too when it does not read.
pub(crate) fn kept_snapshot(s: &Session) -> Option<Arc<OwnData>> {
    let path = kept_snapshot_path(s)?;
    read_told(&path).ok().map(Arc::new)
}

/// [`kept_snapshot`] with its rows, for the evaluator.
pub(crate) fn kept_rows_of(s: &Session) -> Option<Arc<crate::preview::own_rows::OwnRows>> {
    let own = kept_snapshot_path(s).and_then(|p| read_own(&p).ok())?;
    Some(Arc::new(crate::preview::own_rows::OwnRows::of(own.snapshot)))
}

fn kept_snapshot_path(s: &Session) -> Option<PathBuf> {
    let Some(Source::Project { project, .. }) = &s.source else {
        return None;
    };
    readable_snapshot_path(project).filter(|_| s.cache_abf.is_none())
}

/// The project's snapshot, its rows left in the file, when it is the data to read: it exists, no explicit `cache_abf` is
/// set, and the project's `.pbi/cache.abf` (Desktop's data) is not newer.
pub(crate) fn open_snapshot(s: &Session) -> Result<Option<Arc<OwnData>>, String> {
    let Some(path) = active_snapshot(s) else {
        return Ok(None);
    };
    read_told(&path).map(|own| Some(Arc::new(own)))
}

/// The snapshot of the file `path`.
pub(crate) fn read_own(path: &Path) -> Result<OwnData, String> {
    read_file(path, &|_| true, &mut |_| Ok(()), false)
}

/// The snapshot of the file `path`, checked whole, its rows left there: [`OwnData::with_rows`] reads those of some tables.
pub(crate) fn read_told(path: &Path) -> Result<OwnData, String> {
    read_file(path, &|_| false, &mut |_| Ok(()), false)
}

/// A file read for a command that may be stopped (`stops`). Who keeps what they read reads it whole: a file cut
/// short by a question that was cancelled is not a file that does not read.
struct ForACommand {
    file: std::fs::File,
    stops: bool,
}

impl std::io::Read for ForACommand {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.stops {
            bicraft_env::deadline::check()?;
        }
        self.file.read(buf)
    }
}

impl std::io::Seek for ForACommand {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.file.seek(to)
    }
}

fn read_file(
    path: &Path,
    wanted: &dyn Fn(&str) -> bool,
    read: &mut dyn FnMut(&mut StoredTable) -> Result<(), bicraft_data::Error>,
    stops: bool,
) -> Result<OwnData, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let len = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if len > MAX_SNAPSHOT_BYTES as u64 {
        return Err(format!("{}: {len} bytes is too large", path.display()));
    }
    let snapshot = read_some(ForACommand { file, stops }, &snapshot_limits(), wanted, read);
    Ok(OwnData {
        snapshot: snapshot.map_err(|e| format!("{}: {e}", path.display()))?,
        path: path.to_path_buf(),
    })
}

fn snapshot_limits() -> Limits {
    Limits {
        max_bytes: MAX_SNAPSHOT_BYTES,
        max_rows: MAX_ROWS,
        ..Limits::default()
    }
}

/// What a refresh says of a table whose policy it left aside.
pub(crate) fn not_applied(table: &str) -> String {
    format!(
        "table '{table}' has an incremental refresh policy that was not applied (its rows are those from \
         RangeStart to RangeEnd, as in Power BI Desktop): apply_refresh_policy: true applies it, and the next \
         refreshes then follow it"
    )
}

/// The origin of a stored table read by the ranges of its refresh policy (`refresh_ranges.rs`).
pub(crate) const RANGES: &str = "ranges";

/// [`table_fingerprint`], or for a table read by `ranges` that of its query: the partitions and the
/// policy's periods may change, `RangeStart` and `RangeEnd` too, its rows stay those of the query.
pub(crate) fn stored_fingerprint(model: &SemanticModel, t: &Table, ranges: bool) -> u64 {
    if !ranges {
        return table_fingerprint(model, t);
    }
    let query = t
        .extra
        .contains_key("refreshPolicy")
        .then(|| crate::refresh_policy::query_of(t))
        .flatten();
    let mut one = Table {
        name: t.name.clone(),
        columns: t.columns.clone(),
        ..Table::default()
    };
    one.partitions.push(bicraft_model::Partition {
        source_type: "policyRange".into(),
        ..bicraft_model::Partition::default()
    });
    let mut parts = vec![format!("{:016x}", table_fingerprint(model, &one))];
    if let Some(q) = query {
        for (name, text) in crate::datasrc::shared_for(model, &t.name, &q) {
            if name != "RangeStart" && name != "RangeEnd" {
                parts.push(name);
                parts.push(text);
            }
        }
        parts.push(q);
    } else {
        // no policy any more: never the rows' definition
        parts.clear();
    }
    let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
    fingerprint(&refs)
}

/// What a table's stored rows depend on: its partitions, columns, the model's cultures and the
/// shared queries and parameters its M partitions reference.
pub(crate) fn table_fingerprint(model: &SemanticModel, t: &Table) -> u64 {
    let mut parts: Vec<String> = vec!["bicraft-data/1".into(), t.name.clone()];
    parts.push(model.culture.clone().unwrap_or_default());
    parts.push(
        model
            .extra
            .get("sourceQueryCulture")
            .map(Value::to_string)
            .unwrap_or_default(),
    );
    for p in &t.partitions {
        parts.push(p.source_type.clone());
        let expr = p.expression.clone().unwrap_or_default();
        if p.source_type.eq_ignore_ascii_case("m") {
            for (name, text) in crate::datasrc::shared_for(model, &t.name, &expr) {
                parts.push(name);
                parts.push(text);
            }
        }
        parts.push(expr);
    }
    for c in &t.columns {
        parts.push(c.name.clone());
        parts.push(c.source_column.clone().unwrap_or_default());
        parts.push(c.expression.clone().unwrap_or_default());
        parts.push(format!("{:?}", c.data_type));
    }
    let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
    fingerprint(&refs)
}

/// Milliseconds since 1899-12-30T00:00 UTC now, and the ISO text of that instant.
pub(crate) fn now() -> (i64, String) {
    let unix_ms = crate::clock::utc_now_ms();
    let ms = unix_ms.saturating_add(25_569 * 86_400_000);
    let days = unix_ms.div_euclid(86_400_000);
    let secs = unix_ms.rem_euclid(86_400_000) / 1000;
    let (y, m, d) = civil(days);
    let iso = format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    );
    (ms, iso)
}

fn civil(z: i64) -> (i64, i64, i64) {
    bicraft_locale::calendar::civil_from_days(z)
}

/// The connectors `allow` names, and those whose statements the refresh reports. `external_links`: what the
/// command says of Databricks' large results; else the workspace's own setting, else
/// [`crate::cloud_tokens::links_by_default`].
pub(crate) fn connectors(
    s: &Session,
    allow: &[String],
    external_links: Option<bool>,
) -> Result<(Connectors, StatementLogs), String> {
    let mut out = Connectors::new();
    let mut logs = StatementLogs::default();
    for name in allow {
        match name.to_ascii_lowercase().as_str() {
            "databricks" => {
                crate::sandbox::require_network(s, "the Databricks connector")?;
                let provider: bicraft_databricks::TokenProvider = match &s.token_source {
                    Some(TokenSource(p)) => Arc::clone(p),
                    None => Arc::new(token_from_env),
                };
                let given = external_links;
                let external_links = given.unwrap_or_else(|| crate::cloud_tokens::links_by_default(s));
                #[allow(unused_mut)]
                let mut settings = bicraft_databricks::Settings {
                    external_links,
                    ..bicraft_databricks::Settings::default()
                };
                #[cfg(any(test, feature = "fake-endpoints"))]
                if let Some(t) = &s.test_endpoint {
                    settings = bicraft_databricks::Settings {
                        external_links,
                        ..t.settings.clone()
                    };
                }
                let mut c = bicraft_databricks::DatabricksConnector::new(provider, settings)
                    .with_host_tokens(s.cloud_tokens.databricks_hosts())
                    .with_told(crate::call_scope::told_now());
                if given.is_none() {
                    c = c.with_host_links(s.cloud_tokens.databricks_links());
                }
                #[cfg(any(test, feature = "fake-endpoints"))]
                if let Some(t) = &s.test_endpoint {
                    c = c.with_test_endpoint(&t.host, &t.base)?;
                }
                let c = Arc::new(c);
                out.push(c.clone());
                logs.databricks = Some(c);
            }
            "snowflake" => {
                let c = snowflake(s)?;
                out.push(c.clone());
                logs.snowflake = Some(c);
            }
            "sqlserver" => out.push(crate::sqlserver::connector(s)?),
            "synapse" => out.push(crate::sqlserver::synapse_connector(s)?),
            "postgresql" => out.push(crate::postgres::connector(s)?),
            "mysql" => out.push(crate::mysql::connector(s)?),
            "mariadb" => out.push(crate::mysql::mariadb_connector(s)?),
            "vertica" => out.push(crate::postgres::vertica_connector(s)?),
            "datavirtuality" => out.push(crate::postgres::datavirtuality_connector(s)?),
            "db2" => out.push(crate::db2::connector(s)?),
            "informix" => out.push(crate::db2::informix_connector(s)?),
            "saphana" => out.push(crate::hana::connector(s)?),
            "clickhouse" => out.push(crate::clickhouse::connector(s)?),
            "kusto" => out.push(crate::kusto::connector(s)?),
            "analysisservices" => out.push(crate::xmla::connector(s)?),
            "atscale" => out.push(crate::xmla::atscale_connector(s)?),
            "azurestorage" => out.push(crate::azstorage::connector(s)?),
            "cosmosdb" => out.push(crate::cosmosdb::connector(s)?),
            "activedirectory" => out.push(crate::activedirectory::connector(s)?),
            "resourcegraph" => out.push(crate::resourcegraph::connector(s)?),
            "costmanagement" => out.push(crate::resourcegraph::cost_connector(s)?),
            "amazons3" => out.push(crate::amazons3::connector(s)?),
            "amazonathena" => out.push(crate::amazonathena::connector(s)?),
            "deltasharing" => out.push(crate::deltasharing::connector(s)?),
            "fhir" => out.push(crate::fhir::connector(s)?),
            "exasol" => out.push(crate::exasol::connector(s)?),
            "netezza" => out.push(crate::netezza::connector(s)?),
            "oracle" => out.push(crate::oracle::connector(s)?),
            "bigquery" => out.push(crate::bigquery::connector(s)?),
            "salesforce" => out.push(crate::salesforce::connector(s)?),
            "starburst" => out.push(crate::starburst::connector(s)?),
            "opensearch" => out.push(crate::opensearch::connector(s)?),
            "elasticsearch" => out.push(crate::opensearch::elastic_connector(s)?),
            "spark" => out.push(crate::hive::connector(s, bicraft_hive::Flavor::Spark)?),
            "impala" => out.push(crate::hive::connector(s, bicraft_hive::Flavor::Impala)?),
            "hivellap" => out.push(crate::hive::connector(s, bicraft_hive::Flavor::HiveLlap)?),
            "azurehivellap" => out.push(crate::hive::connector(s, bicraft_hive::Flavor::AzureHiveLlap)?),
            "web" => out.push(crate::webdata::web(s)?),
            "odata" => out.push(crate::webdata::odata(s)?),
            "sharepoint" => out.push(crate::webdata::sharepoint(s)?),
            "hdfs" => out.push(crate::webdata::hdfs(s)?),
            "googlesheets" => out.push(crate::google_sheets::connector(s)?),
            "googleanalytics" => out.push(crate::google_analytics::connector(s)?),
            "smartsheet" => out.push(crate::smartsheet::connector(s)?),
            "sdmx" => out.push(crate::webdata::sdmx(s)?),
            "python" => out.push(crate::scripting::connector(s, bicraft_scripts::Language::Python)?),
            "r" => out.push(crate::scripting::connector(s, bicraft_scripts::Language::R)?),
            other => {
                return Err(format!(
                    "unknown connector `{other}` in allow_connectors (bicraft runs: {})",
                    CONNECTORS.join(", ")
                ));
            }
        }
    }
    Ok((out, logs))
}

/// The Snowflake connector of the session.
fn snowflake(s: &Session) -> Result<Arc<bicraft_snowflake::SnowflakeConnector>, String> {
    crate::sandbox::require_network(s, "the Snowflake connector")?;
    let provider: bicraft_snowflake::TokenProvider = match &s.snowflake_token_source {
        Some(SnowflakeTokenSource(p)) => Arc::clone(p),
        None => Arc::new(bicraft_snowflake::token_from_env),
    };
    #[cfg(any(test, feature = "fake-endpoints"))]
    if let Some((host, base, settings)) = &s.snowflake_test_endpoint {
        let c = bicraft_snowflake::SnowflakeConnector::new(provider, settings.clone())
            .with_host_tokens(s.cloud_tokens.snowflake_hosts())
            .with_told(crate::call_scope::told_now());
        return Ok(Arc::new(c.with_test_endpoint(host, base)?));
    }
    Ok(Arc::new(
        bicraft_snowflake::SnowflakeConnector::new(provider, bicraft_snowflake::Settings::default())
            .with_host_tokens(s.cloud_tokens.snowflake_hosts())
            .with_told(crate::call_scope::told_now()),
    ))
}

pub(crate) fn string_list(p: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(vec![s.clone()])),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("`{key}` must be a list of names"))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(_) => Err(format!("`{key}` must be a list of names")),
    }
}

/// A table loaded or computed by this refresh.
struct Loaded {
    name: String,
    origin: &'static str,
    columns: Vec<StoredColumn>,
    millis: u64,
    statements: Vec<Value>,
    /// Its rows are the previous refresh's, its sources unchanged (`refresh_cache.rs`).
    reused: bool,
    /// The ranges of its refresh policy its rows were read by (`refresh_ranges.rs`).
    ranges: Option<(Box<Job>, State)>,
    /// The rows of each of its partitions, when known.
    parts: Vec<usize>,
}

/// Values converted to the column type, as Analysis Services stores them.
fn stored_column(
    model: &SemanticModel,
    name: &str,
    t: DataType,
    values: Vec<CellValue>,
    imported: bool,
) -> Result<ColumnData, String> {
    let (values, data_type) =
        crate::pbix_struct::coerce(values, t).map_err(|e| format!("column `{name}`: {e}"))?;
    Ok(ColumnData {
        name: name.to_string(),
        data_type,
        values: crate::datasrc::stored_values(model, imported, &values),
    })
}

/// Calculated table `t` as evaluated (`r`): its columns named and typed as the model's.
pub(crate) fn calculated_data(
    model: &SemanticModel,
    t: &Table,
    r: crate::preview::EvalTable,
) -> Result<TableData, String> {
    let mut cols = Vec::with_capacity(r.columns.len());
    for (name, ty, values) in r.columns {
        cols.push(stored_column(
            model,
            &name,
            ty.unwrap_or(DataType::Unknown),
            values,
            false,
        )?);
    }
    let data = TableData::new(cols).map_err(|e| e.to_string())?;
    bicraft_data::conform(data, &t.columns).map_err(|e| e.to_string())
}

/// `model.refresh`; see the module docs. A refresh that succeeds also makes the session read its
/// DirectQuery tables from their sources again (`direct_query.rs`).
pub(crate) fn model_refresh(s: &mut Session, p: &Value) -> Result<Value, String> {
    let schema = opt_bool(p, "schema")?.unwrap_or(false);
    // a project's schema step changes the session's model first (a PBIX's goes into the file's
    // saved model, refresh_pbix.rs); put back when the rows do not load
    let mut saved = None;
    let mut schema_out = None;
    if schema && (matches!(s.source, Some(Source::Project { .. })) || crate::fetched::in_no_file(s)) {
        saved = Some(crate::model_props::Saved::take(s));
        match project_schema(s, p) {
            Ok(v) => schema_out = Some(v),
            Err(e) => {
                if let Some(x) = saved {
                    x.restore(s);
                }
                return Err(e);
            }
        }
    }
    let r = refresh_tables(s, p, schema);
    let r = match (r, saved) {
        (Ok(mut v), _) => {
            if let Some(x) = schema_out {
                v["schema"] = x;
            }
            Ok(v)
        }
        (Err(e), Some(x)) => {
            x.restore(s);
            Err(e)
        }
        (Err(e), None) => Err(e),
    };
    // no autodetect after load here: Desktop 2.160.1233.0's refresh adds no relationship, even
    // with the option on; Get data's Load and Close & Apply do (editor_settings.rs)
    if r.is_ok() {
        // the folder allowed for this refresh stays allowed, as the one of an import
        if let Ok(Some(Some(root))) = crate::datasrc::data_root_param(p) {
            s.data_root = Some(root);
        }
        crate::direct_query::read_again(s);
        // the report's aggregations are built over the new data while the session is idle
        s.preview.refreshed();
    }
    r
}

/// The schema step of `model.refresh {schema: true}` on a project: the session's model takes
/// each refreshed table's query columns (`refresh_scope.rs`).
fn project_schema(s: &mut Session, p: &Value) -> Result<Value, String> {
    let wanted = string_list(p, "tables")?;
    let (root, connectors) = crate::refresh_scope::reader_params(s, p)?;
    let r = crate::refresh_scope::Reader {
        root: root.as_deref(),
        connectors,
        privacy: s.privacy.clone(),
    };
    let model = crate::commands::model(s)?;
    let plan = crate::refresh_scope::read(model, wanted.as_deref(), &r)?;
    let mut next = model.clone();
    let (changed, unchanged) = crate::refresh_scope::apply_plan(&mut next, &plan)?;
    let mut out = json!({"tables": changed, "unchanged": unchanged});
    if out["tables"] != json!([]) {
        let notes = crate::auto_date::follow(model, &mut next, s.report.as_ref());
        if !notes.is_empty() {
            out["auto_date_tables"] = json!(notes);
        }
        s.model = Some(next);
        s.dirty = true;
    }
    Ok(out)
}

/// The warning of a refresh that could not compute `not_computed`, calculated tables and columns; `None`: it computed all.
fn incomplete(not_computed: &[Value]) -> Option<String> {
    /// The names said; the others are counted.
    const NAMED: usize = 5;
    let name = |v: &Value| {
        let table = v.get("table").and_then(Value::as_str).unwrap_or_default();
        match v.get("column").and_then(Value::as_str) {
            Some(c) => format!("'{table}'[{c}]"),
            None => format!("'{table}'"),
        }
    };
    let names: Vec<String> = not_computed.iter().take(NAMED).map(name).collect();
    let more = not_computed.len().saturating_sub(NAMED);
    let more = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    (!names.is_empty()).then(|| {
        format!(
            "the refresh is incomplete: {}{more} could not be computed and hold no values; what reads them fails \
             (the reasons are in not_computed)",
            names.join(", ")
        )
    })
}

/// What to say of a refresh that wrote nothing.
fn unrefreshed(why: String) -> String {
    format!("nothing was refreshed: {why}")
}

fn refresh_tables(s: &mut Session, p: &Value, schema: bool) -> Result<Value, String> {
    allow(
        p,
        &[
            "schema",
            "tables",
            "allow_connectors",
            "external_links",
            "data_root",
            "force",
            "backup",
            "utc_offset_minutes",
            "full",
            "apply_refresh_policy",
            "effective_date",
            "partitions",
            "hold",
        ],
    )?;
    // `utc_offset_minutes`: local time minus UTC for the M clock functions and the calculated
    // tables' and columns' NOW()/UTCNOW(), as dax.evaluate's (default the process's local clock)
    let offset_minutes = match p.get("utc_offset_minutes") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_i64() {
            Some(m) if (-1080..=1080).contains(&m) => i32::try_from(m).ok(),
            _ => return Err("`utc_offset_minutes` must be an integer from -1080 to 1080".into()),
        },
    };
    let force = opt_bool(p, "force")?.unwrap_or(false);
    let backup = opt_bool(p, "backup")?.unwrap_or(false);
    if matches!(s.source, Some(Source::Package { .. })) && !crate::fetched::holds(s, p)? {
        // a PBIX: the new rows go into its DataModel (refresh_pbix.rs)
        let wanted = string_list(p, "tables")?;
        let allow_list = string_list(p, "allow_connectors")?.unwrap_or_default();
        let external_links = opt_bool(p, "external_links")?;
        let given_root = crate::datasrc::data_root_param(p)?;
        let root = crate::datasrc::effective_root(&given_root, s.data_root.as_deref());
        let (conns, logs) = connectors(s, &allow_list, external_links)?;
        let (clock, refreshed_at) = now();
        let policy = Asked::of(p, clock, offset_minutes)?;
        let connector_names = conns.names().into_iter().map(str::to_string).collect();
        return crate::refresh_pbix::refresh(
            s,
            crate::refresh_pbix::Request {
                wanted,
                root,
                connectors: conns,
                privacy: s.privacy.clone(),
                connector_names,
                logs,
                clock,
                offset_minutes,
                refreshed_at,
                force,
                backup,
                schema,
                // every query runs again, none is reused from the previous refresh (G126)
                full: opt_bool(p, "full")?.unwrap_or(false),
                policy,
            },
        );
    }
    if crate::fetched::holds(s, p)? {
        return crate::fetched::refresh(s, p, offset_minutes);
    }
    // (what is computed from the rows held is computed from those of the file)
    let held = crate::fetched::write_down(s, bicraft_env::deadline::here());
    let mut out = refresh_project(s, p, offset_minutes, false)?;
    if let Some(w) = out.get_mut("warnings").and_then(Value::as_array_mut) {
        w.extend(held.into_iter().map(Value::String));
    }
    Ok(out)
}

/// The refresh of a project's tables into its own data. `held`: the rows of the tables named are those the session holds
/// ([`crate::fetched`]), no source is asked.
pub(crate) fn refresh_project(
    s: &mut Session,
    p: &Value,
    offset_minutes: Option<i32>,
    held: bool,
) -> Result<Value, String> {
    let full = held || opt_bool(p, "full")?.unwrap_or(false);
    let Some(Source::Project { project, .. }) = &s.source else {
        return Err(
            "model.refresh refreshes a PBIP project or a PBIX file: open one first (a PBIT holds no data, a \
             model.bim no partitions' rows)"
                .into(),
        );
    };
    let path = snapshot_path(project).ok_or("the project has no semantic model folder")?;
    let model = crate::commands::model(s)?;
    let wanted = string_list(p, "tables")?;
    let allow_list = string_list(p, "allow_connectors")?.unwrap_or_default();
    let external_links = opt_bool(p, "external_links")?;
    let given_root = crate::datasrc::data_root_param(p)?;
    let root = crate::datasrc::effective_root(&given_root, s.data_root.as_deref());
    if let Some(w) = &wanted {
        for name in w {
            if !model.tables.iter().any(|t| t.name.same_name(name)) {
                return Err(crate::not_found::table(model, name));
            }
        }
    }
    // a refresh of the whole model leaves out the tables whose Include in report refresh is off
    let in_scope = |t: &Table| match &wanted {
        Some(w) => w.iter().any(|n| n.eq_ignore_ascii_case(&t.name)),
        None => !crate::refresh_scope::excluded(t),
    };
    let (conns, logs) = connectors(s, &allow_list, external_links)?;
    let (clock, refreshed_at) = now();
    let policy = Asked::of(p, clock, offset_minutes)?;
    let started = Instant::now();
    // the previous refresh's rows: kept for the tables out of scope, reused for the queries
    // whose definition, options and sources did not change (refresh_cache.rs)
    let previous = open_snapshot(s).ok().flatten();
    // the tables out of scope that are read from it, or from an older one for what cache.abf does not hold
    let newest = crate::newest_rows::of(s).filter(|n| !n.kept.is_empty());
    let prior = newest
        .as_ref()
        .and_then(|_| previous.clone().or_else(|| kept_snapshot(s)));
    // the tables an earlier load holds, so that the relationships from the sources know the new
    // ones (relationship_source.rs): the previous snapshot's; without one, `None` (every table) when the
    // project's data is Desktop's cache.abf, whose tables are not listed here
    let loaded_before: Option<Vec<String>> = match &previous {
        Some(prev) => Some(prev.snapshot.tables.iter().map(|t| t.name.clone()).collect()),
        None if s.cache_abf.is_some()
            || bicraft_pbip::cache_abf_path(project).is_some_and(|p| p.is_file()) =>
        {
            None
        }
        None => Some(Vec::new()),
    };
    let cached: Vec<crate::refresh_cache::Entry> = match &previous {
        Some(prev) if !full => crate::refresh_cache::entries(&prev.snapshot.notes),
        _ => Vec::new(),
    };
    let mut entries: Vec<crate::refresh_cache::Entry> = Vec::new();
    // where the rows of the tables not read again came from (kept_rows.rs)
    let rows_of = prior
        .as_ref()
        .map(|p| crate::kept_rows::entries(&p.snapshot.notes))
        .unwrap_or_default();
    let held_parts = |table: &str, rows: usize| {
        crate::kept_rows::partition_rows(rows_of.get(table), rows).unwrap_or_default()
    };

    // 1. Import tables (M partitions): each table's options here, then the queries in parallel
    //    (refresh_parallel.rs), the results taken in model order.
    let mut loaded: Vec<Loaded> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    let mut calculated: Vec<&Table> = Vec::new();
    if wanted.is_none() {
        for t in model.tables.iter().filter(|t| crate::refresh_scope::excluded(t)) {
            skipped.push(json!({"table": t.name, "reason": crate::refresh_scope::EXCLUDED_REASON}));
        }
    }
    /// A table of step 1: loaded already (its previous rows reused), or a query to run.
    enum Slot<'m> {
        Reused(Box<Loaded>, crate::refresh_cache::Entry),
        Query {
            t: &'m Table,
            definition: u64,
            options: Vec<String>,
            trace: bicraft_data::stamp::Trace,
        },
        Ranges(&'m Table, Box<Job>, bicraft_data::stamp::Trace),
    }
    /// What a job of the pool loads: a table's partitions, or the ranges of its refresh policy.
    enum Query<'m> {
        Partitions(&'m Table, Vec<bicraft_data::SourceOptions>),
        Ranges(&'m Table, Box<Job>, Box<bicraft_data::SourceOptions>),
    }
    let halt = crate::refresh_parallel::Halt::of(s);
    let mut slots: Vec<Slot<'_>> = Vec::new();
    let mut queries: Vec<Query<'_>> = Vec::new();
    let mut policy_warnings: Vec<String> = Vec::new();
    let mut policy_not_applied: Vec<&str> = Vec::new();
    let options_of = |t: &Table, expr: &str| {
        let limits = Limits {
            max_rows: MAX_ROWS,
            max_millis: 0,
            ..Limits::default()
        };
        let mut opts =
            crate::datasrc::source_options(Some(model), &s.privacy, &t.name, expr, root.as_deref(), limits);
        opts.connectors = conns.clone();
        opts.currencies = crate::datasrc::currencies(&t.columns);
        crate::clock::set_on(&mut opts, clock, offset_minutes);
        opts.cancel = Some(halt.cancel());
        opts
    };
    // (the ranges of a PBIX saved as this project are in its cache.abf until a first refresh)
    let ranged_only = |t: &&Table| {
        in_scope(t)
            && crate::refresh_ranges::ranged(t)
            && previous.as_ref().and_then(|p| p.ranges(t)).is_none()
    };
    let ranged_only: Vec<&Table> = model.tables.iter().filter(ranged_only).collect();
    let cached_ranges = stoppable(|| Ok(crate::refresh_cached::of(s, model, &ranged_only)))?;
    let cached_of = |t: &Table| cached_ranges.iter().find(|(_, st)| st.name == t.name);
    for t in model.tables.iter().filter(|t| in_scope(t)) {
        if t.partitions.is_empty() {
            skipped.push(json!({"table": t.name, "reason": "no partition"}));
            continue;
        }
        if t.partitions
            .iter()
            .all(|p| p.source_type.eq_ignore_ascii_case("calculated"))
        {
            calculated.push(t);
            continue;
        }
        let own = previous.as_ref().and_then(|p| p.ranges(t));
        let applied = own.is_some();
        let held = own
            .filter(|_| previous.as_ref().is_some_and(|p| p.fresh(model, t).is_some()))
            .map(|o| o.parts)
            .or_else(|| cached_of(t).map(|(held, _)| held.clone()));
        let poll = |source: &str, polling: &str, start: i64, end: i64| {
            if halt.stops() {
                return Err("not tried after another table's failure".to_string());
            }
            crate::refresh_ranges::poll(model, t, (source, polling), (start, end), |e| options_of(t, e))
                .map_err(|e| {
                    halt.note(&e);
                    format!(
                        "its polling expression: {}",
                        crate::datasrc::describe(&e, root.as_deref())
                    )
                })
        };
        match crate::refresh_ranges::decide(t, held, applied, &policy, poll) {
            Ok(Decision::Plain) => {}
            Ok(Decision::NotApplied) => {
                policy_warnings.push(not_applied(&t.name));
                policy_not_applied.push(&t.name);
            }
            Ok(Decision::Ranges(job)) => {
                policy_warnings.extend_from_slice(job.warnings());
                let mut opts = options_of(t, &job.source);
                let trace = bicraft_data::stamp::Trace::new();
                opts.trace = Some(trace.clone());
                queries.push(Query::Ranges(t, job.clone(), Box::new(opts)));
                slots.push(Slot::Ranges(t, job, trace));
                continue;
            }
            Ok(Decision::Skip(reason)) => {
                skipped.push(json!({"table": t.name, "reason": reason}));
                continue;
            }
            Err(e) => {
                failures.push(format!("table '{}': {e}", t.name));
                continue;
            }
        }
        if let Some(p) = t
            .partitions
            .iter()
            .find(|p| !p.source_type.eq_ignore_ascii_case("m"))
        {
            skipped.push(json!({"table": t.name, "reason": format!("partition source `{}` is not refreshed by bicraft", p.source_type)}));
            continue;
        }
        if t.partitions.iter().any(|p| {
            p.mode
                .as_deref()
                .is_some_and(|m| m.eq_ignore_ascii_case("directQuery"))
        }) {
            skipped.push(json!({"table": t.name, "reason": "DirectQuery partitions hold no imported rows"}));
            continue;
        }
        let t0 = Instant::now();
        let trace = bicraft_data::stamp::Trace::new();
        let mut options: Vec<String> = Vec::with_capacity(t.partitions.len());
        let mut part_opts = Vec::with_capacity(t.partitions.len());
        for part in &t.partitions {
            let expr = part.expression.as_deref().unwrap_or_default();
            let mut opts = options_of(t, expr);
            options.push(crate::refresh_cache::options_text(expr, &opts));
            opts.trace = Some(trace.clone());
            part_opts.push(opts);
        }
        let definition = table_fingerprint(model, t);
        // the previous rows, when nothing the query read can have changed
        let reusable = previous.as_ref().and_then(|prev| {
            let st = prev.fresh(model, t)?;
            let e = cached.iter().find(|e| e.table == t.name)?;
            e.current(definition, &options).then(|| (st, e.clone()))
        });
        if let Some((st, e)) = reusable {
            // its data columns only: the calculated columns are computed again below
            let calculated = |n: &str| {
                t.columns
                    .iter()
                    .any(|c| c.expression.is_some() && c.name.same_name(n))
            };
            // (left in the file until something is to be written)
            let columns = st.columns.iter().filter(|c| !calculated(&c.name));
            slots.push(Slot::Reused(
                Box::new(Loaded {
                    name: t.name.clone(),
                    origin: "m",
                    columns: columns.cloned().collect(),
                    millis: u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX),
                    statements: Vec::new(),
                    reused: true,
                    ranges: None,
                    parts: held_parts(&t.name, st.row_count()),
                }),
                e,
            ));
            continue;
        }
        queries.push(Query::Partitions(t, part_opts));
        slots.push(Slot::Query {
            t,
            definition,
            options,
            trace,
        });
    }
    if failures.is_empty() {
        policy.named(slots.iter().any(|x| matches!(x, Slot::Ranges(..))))?;
    }
    // a connector that logs its statements logs them for the whole session: its tables load one
    // at a time, so that each table reports its own
    let width = if logs.tracks() {
        1
    } else {
        crate::refresh_parallel::width(model)
    };
    let shelf = Shelf::new();
    let pool = s.preview.memory_pool();
    let loads = Loads {
        model,
        root: root.as_deref(),
        halt: &halt,
        pool,
        told: s.writing.as_ref(),
        diagnostics: &s.query_diagnostics,
    };
    // the rows of the last refresh that a table keeps beside those it reads
    let ranged: Vec<&str> = queries
        .iter()
        .filter_map(|q| match q {
            Query::Ranges(t, ..) => previous.as_ref()?.fresh(model, t).map(|st| st.name.as_str()),
            Query::Partitions(..) => None,
        })
        .collect();
    let ranged = match &previous {
        Some(prev) if !ranged.is_empty() => {
            Some(stoppable(|| prev.with_rows(&ranged, &shelf)).map_err(unrefreshed)?)
        }
        _ => None,
    };
    let told = s.writing.clone();
    let load = |query: &Query<'_>| {
        if halt.stops() {
            return Ok(None);
        }
        let t0 = Instant::now();
        if let (Query::Partitions(t, _) | Query::Ranges(t, ..), Some(told)) = (query, &told) {
            told.tell(crate::Writing::Loading(&t.name));
        }
        let data = match query {
            Query::Partitions(t, _) if held => crate::fetched::stored_columns(s, model, t, &shelf),
            Query::Partitions(t, opts) => load_query(&loads, t, opts),
            Query::Ranges(t, job, opts) => {
                let held = ranged.as_ref().and_then(|p| p.fresh(model, t));
                let held = held.or_else(|| cached_of(t).map(|(_, st)| st));
                load_ranges(&loads, t, job, opts, held, MAX_ROWS)
            }
        };
        // a failing table's statements are its own too
        let statements = if width == 1 { logs.take() } else { Vec::new() };
        let (mut columns, rows) = data?;
        // (those held went there one by one)
        if !held {
            shelf.take(&mut columns).map_err(|e| e.to_string())?;
        }
        Ok(Some((
            columns,
            rows,
            u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX),
            statements,
        )))
    };
    let within = crate::refresh_parallel::Within {
        room: &|| pool.limit().is_none_or(|limit| pool.stats().used <= limit / 2),
        refused: &|r: &Result<_, String>| r.as_ref().is_err_and(|e| bicraft_mem::Refused::is_said_in(e)),
    };
    let mut results = crate::refresh_parallel::run_within(width, &queries, load, &within).into_iter();
    drop(ranged);
    if s.is_cancelled() {
        return Err(format!("nothing was refreshed: {}", crate::CANCELLED));
    }
    let mut not_tried: Vec<String> = Vec::new();
    let failed = |t: &Table, e: &str| {
        let hint = if e.contains("external source, not evaluated") && allow_list.is_empty() {
            " (pass allow_connectors, e.g. [\"databricks\"], to let bicraft run it)"
        } else {
            ""
        };
        format!("table '{}': {e}{hint}", t.name)
    };
    let mut unread: Vec<String> = Vec::new();
    for slot in slots {
        match slot {
            Slot::Reused(l, e) => {
                unread.extend(e.said.iter().cloned());
                entries.push(e);
                loaded.push(*l);
            }
            Slot::Ranges(t, job, trace) => match results.next() {
                Some(Ok(None)) => not_tried.push(t.name.clone()),
                Some(Ok(Some((columns, rows, millis, statements)))) => {
                    let state = job.state(&rows, &refreshed_at);
                    unread.extend(crate::refresh_cache::remarks(&t.name, &trace));
                    loaded.push(Loaded {
                        name: t.name.clone(),
                        origin: "m",
                        columns,
                        millis,
                        statements,
                        reused: false,
                        ranges: Some((job, state)),
                        parts: rows,
                    });
                }
                Some(Err(e)) => failures.push(failed(t, &e)),
                None => failures.push(format!("table '{}': its load did not run", t.name)),
            },
            Slot::Query {
                t,
                definition,
                options,
                trace,
            } => match results.next() {
                Some(Ok(None)) => not_tried.push(t.name.clone()),
                Some(Ok(Some((columns, rows, millis, statements)))) => {
                    unread.extend(crate::refresh_cache::remarks(&t.name, &trace));
                    if let Some(e) =
                        crate::refresh_cache::Entry::recorded(&t.name, definition, &options, &trace)
                    {
                        entries.push(e);
                    }
                    loaded.push(Loaded {
                        name: t.name.clone(),
                        origin: "m",
                        columns,
                        millis,
                        statements,
                        reused: false,
                        ranges: None,
                        parts: rows,
                    });
                }
                Some(Err(e)) => failures.push(failed(t, &e)),
                None => failures.push(format!("table '{}': its load did not run", t.name)),
            },
        }
    }
    failures.extend(crate::refresh_parallel::not_tried(&not_tried));
    if !failures.is_empty() {
        return Err(format!(
            "nothing was refreshed (every import table must load): {}",
            said_once(&failures)
        ));
    }
    if let Some(prev) = &previous {
        for l in loaded.iter().filter(|l| !l.reused) {
            let before = prev.snapshot.table(&l.name).map_or(0, |t| t.row_count());
            unread.extend(crate::refresh_cache::emptied_remark(
                &l.name,
                before,
                rows(&l.columns),
            ));
        }
    }
    // The tables loaded for the first time (the result's `new_tables` and the relationships from
    // the sources): not in an earlier load.
    let new_tables: Vec<String> = match &loaded_before {
        Some(before) => loaded
            .iter()
            .filter(|l| !l.reused && !before.iter().any(|b| b.eq_ignore_ascii_case(&l.name)))
            .map(|l| l.name.clone())
            .collect(),
        None => Vec::new(),
    };
    // Relationships from the data sources (File › Options › Data load, relationship_source.rs):
    // the keys among the new tables when importing them is on, the imported ones followed when
    // updating them is on. Applied to the model after the snapshot is written.
    let recorded = previous
        .as_ref()
        .map(|p| crate::relationship_source::recorded(&p.snapshot.notes))
        .unwrap_or_default();
    let import_keys = !held && crate::editor_settings::get(s, crate::editor_settings::IMPORT) == Some(true);
    let follow_keys = !held && crate::editor_settings::get(s, crate::editor_settings::REFRESH) == Some(true);
    let source_rels = ((import_keys && !new_tables.is_empty()) || (follow_keys && !recorded.is_empty()))
        .then(|| {
            let (keys, passed) = crate::relationship_source::read(
                model,
                &crate::relationship_source::Reader {
                    connectors: &conns,
                    privacy: &s.privacy,
                    root: root.as_deref(),
                    clock,
                    offset_minutes,
                },
            );
            crate::relationship_source::plan(
                model,
                keys,
                passed,
                import_keys,
                follow_keys,
                &new_tables,
                &recorded,
            )
        });
    let rels_change = source_rels.as_ref().is_some_and(|p| !p.is_empty());
    // Every table in scope kept its rows and nothing is computed over them: the snapshot already
    // holds this refresh's data and is not written again (refresh_cache.rs).
    let computes = !calculated.is_empty()
        || model
            .tables
            .iter()
            .filter(|t| in_scope(t))
            .any(|t| t.columns.iter().any(|c| c.expression.is_some()));
    if let Some(prev) = &previous
        && !loaded.is_empty()
        && loaded.iter().all(|l| l.reused)
        && !computes
        && !rels_change
    {
        let report: Vec<Value> = loaded
            .iter()
            .map(|l| {
                json!({"table": l.name, "origin": l.origin, "rows": rows(&l.columns),
                       "columns": l.columns.len(), "ms": l.millis, "statements": [], "reused": true})
            })
            .collect();
        let reused: Vec<&str> = loaded.iter().map(|l| l.name.as_str()).collect();
        return Ok(json!({
            "path": path.display().to_string(),
            "refreshed_at": prev.snapshot.refreshed_at,
            "bytes": std::fs::metadata(&path).map(|m| m.len()).ok(),
            "tables": report,
            "kept": prev.snapshot.tables.len().saturating_sub(loaded.len()),
            "reused": reused,
            "written": false,
            "skipped": skipped,
            "not_computed": [],
            "connectors": conns.names(),
            "elapsed_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "warnings": ([policy_warnings, unread].concat()),
            "policy_not_applied": policy_not_applied,
        }));
    }

    // 2. Calculated tables and columns, over the refreshed tables (and the previous snapshot's
    //    other tables when only some were refreshed).
    let mut kept: Vec<crate::newest_rows::Taken> = Vec::new();
    // the rows left in the file of the last refresh that this one keeps
    let is_kept = |t: &&Table| !in_scope(t);
    let mut wanted_rows: Vec<&str> = Vec::new();
    if let (Some(n), Some(_)) = (&newest, &prior) {
        let of = model.tables.iter().filter(is_kept);
        let of = of.filter_map(|t| n.kept.get(&t.name.to_lowercase()));
        wanted_rows.extend(of.map(|k| k.stored.as_str()));
    }
    wanted_rows.extend(loaded.iter().filter(|l| l.reused).map(|l| l.name.as_str()));
    let filled = match prior.as_ref().or(previous.as_ref()) {
        Some(own) if !wanted_rows.is_empty() => {
            Some(stoppable(|| own.with_rows(&wanted_rows, &shelf)).map_err(unrefreshed)?)
        }
        _ => None,
    };
    for l in loaded.iter_mut().filter(|l| l.reused) {
        let st = filled.as_ref().and_then(|own| own.snapshot.table(&l.name));
        for c in &mut l.columns {
            let there = st.and_then(|st| st.column(&c.name));
            *c = there
                .ok_or_else(|| format!("table '{}': its rows are not there", l.name))?
                .clone();
        }
    }
    if let (Some(n), Some(prior), Some(filled)) = (&newest, &prior, &filled) {
        let scope = |t: &crate::newest_rows::Taken| {
            let of = model.tables.iter().find(|x| x.name == t.table.name);
            of.is_none_or(in_scope)
        };
        kept = crate::newest_rows::taken(&n.kept, filled, model)?;
        kept.retain(|t| !scope(t));
        // a kept table keeps what its rows were read from
        let read = crate::refresh_cache::entries(&prior.snapshot.notes).into_iter();
        entries.extend(read.filter(|e| kept.iter().any(|k| k.table.name == e.table && k.from == e.table)));
    }
    drop(filled);
    // what is computed from the tables read again is computed again with them
    let read_again: Vec<String> = loaded.iter().map(|l| l.name.clone()).collect();
    let stale = crate::recalc::readers(model, &read_again);
    let computed_again = |name: &String| stale.tables.contains(name);
    let (again, mut kept): (Vec<_>, Vec<_>) = kept.into_iter().partition(|k| computed_again(&k.table.name));
    for k in &mut kept {
        let gone = |c: &StoredColumn| {
            let same = |(t, x): &(String, String)| *t == k.table.name && x.eq_ignore_ascii_case(&c.name);
            stale.columns.iter().any(same)
        };
        k.table.columns.retain(|c| !gone(c));
    }
    enum Work<'m> {
        Table(&'m Table),
        Column(&'m Table, &'m bicraft_model::Column),
    }
    let mut work: Vec<Work<'_>> = calculated.iter().map(|t| Work::Table(t)).collect();
    for t in model.tables.iter().filter(|t| in_scope(t)) {
        for c in t.columns.iter().filter(|c| c.expression.is_some()) {
            work.push(Work::Column(t, c));
        }
    }
    for t in model.tables.iter().filter(|t| !in_scope(t)) {
        if again.iter().any(|k| k.table.name == t.name) {
            work.push(Work::Table(t));
        }
        let Some(k) = kept.iter().find(|k| k.table.name == t.name) else {
            continue;
        };
        let there = |c: &&bicraft_model::Column| k.table.column(&c.name).is_some();
        let missing = t.columns.iter().filter(|c| c.expression.is_some() && !there(c));
        work.extend(missing.map(|c| Work::Column(t, c)));
    }
    let mut ev = crate::preview::StructEval::new(None, model.clone(), MAX_ROWS);
    ev.set_clock(Some(clock), offset_minutes);
    ev.set_data_root(root.clone());
    // (nothing is made ready when nothing is computed, and only what an expression reads when something is)
    if !work.is_empty() {
        for k in &kept {
            ev.provide_kept(&k.table.name, &k.table.columns);
        }
        for l in &loaded {
            ev.provide_kept(&l.name, &l.columns);
        }
    }
    let mut not_computed: Vec<Value> = Vec::new();
    let mut last_errors: Vec<(String, Option<String>, String)> = Vec::new();
    for _ in 0..MAX_PASSES {
        if work.is_empty() {
            break;
        }
        last_errors.clear();
        let mut progressed = false;
        let mut next = Vec::new();
        for w in std::mem::take(&mut work) {
            match w {
                Work::Table(t) => {
                    let t0 = Instant::now();
                    let expr = t
                        .partitions
                        .first()
                        .and_then(|p| p.expression.clone())
                        .unwrap_or_default();
                    let result = ev.table(&expr).and_then(|r| calculated_data(model, t, r));
                    let result =
                        result.and_then(|d| d.try_into().map_err(|e: bicraft_data::Error| e.to_string()));
                    match result {
                        Ok(columns) => {
                            let mut columns: Vec<StoredColumn> = columns;
                            progressed = true;
                            shelf.take(&mut columns).map_err(|e| e.to_string())?;
                            ev.provide_kept(&t.name, &columns);
                            loaded.push(Loaded {
                                name: t.name.clone(),
                                origin: "dax",
                                columns,
                                millis: u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX),
                                statements: Vec::new(),
                                reused: false,
                                ranges: None,
                                parts: Vec::new(),
                            });
                            for c in t.columns.iter().filter(|c| c.expression.is_some()) {
                                next.push(Work::Column(t, c));
                            }
                        }
                        Err(e) => {
                            last_errors.push((t.name.clone(), None, e));
                            next.push(Work::Table(t));
                        }
                    }
                }
                Work::Column(t, c) => {
                    let read = loaded
                        .iter_mut()
                        .find(|l| l.name == t.name)
                        .map(|l| &mut l.columns);
                    let owner = read.or_else(|| {
                        let k = kept.iter_mut().find(|k| k.table.name == t.name);
                        k.map(|k| &mut k.table.columns)
                    });
                    let Some(owner) = owner else {
                        // its table is not loaded (yet)
                        last_errors.push((
                            t.name.clone(),
                            Some(c.name.clone()),
                            "its table has no data".into(),
                        ));
                        next.push(Work::Column(t, c));
                        continue;
                    };
                    let expr = c.expression.clone().unwrap_or_default();
                    let result = ev.column(&t.name, &expr).and_then(|v| {
                        let (rows, data_type) = crate::pbix_struct::coerce_typed(&v, c.data_type)
                            .map_err(|e| format!("column `{}`: {e}", c.name))?;
                        let rows = crate::pbix_struct::stored_coded(model, false, rows)?;
                        Ok(StoredColumn::new(c.name.clone(), data_type, rows))
                    });
                    match result {
                        Ok(col) => {
                            progressed = true;
                            let rows = col.rows().map_err(|e| e.to_string())?;
                            ev.provide_column(&t.name, &c.name, &rows)?;
                            drop(rows);
                            let mut cols = std::mem::take(owner);
                            cols.retain(|x| !x.name.eq_ignore_ascii_case(&c.name));
                            cols.push(col);
                            if let Some(col) = cols.last_mut() {
                                shelf.take(std::slice::from_mut(col)).map_err(|e| e.to_string())?;
                            }
                            *owner = checked(cols).map_err(|e| format!("table '{}': {e}", t.name))?;
                        }
                        Err(e) => {
                            last_errors.push((t.name.clone(), Some(c.name.clone()), e));
                            next.push(Work::Column(t, c));
                        }
                    }
                }
            }
        }
        work = next;
        if !progressed {
            break;
        }
    }
    // (its columns are not held while the file is written)
    drop(ev);
    for (table, column, reason) in last_errors {
        not_computed.push(json!({"table": table, "column": column, "reason": reason}));
    }

    // 3. Write the snapshot (atomically).
    let mut notes = vec![("refresh".to_string(), "model.refresh".to_string())];
    for c in conns.names() {
        notes.push(("connector".into(), c.into()));
    }
    notes.extend(
        entries
            .iter()
            .map(crate::refresh_cache::Entry::note)
            .filter(|(_, v)| v.len() <= crate::refresh_cache::MAX_NOTE_BYTES)
            .take(crate::refresh_cache::MAX_NOTES),
    );
    // the relationships imported from the sources, after this refresh's changes
    notes.extend(
        source_rels
            .as_ref()
            .map_or_else(
                || crate::relationship_source::Plan::default().recorded_after(&recorded, model),
                |p| p.recorded_after(&recorded, model),
            )
            .iter()
            .map(crate::relationship_source::Link::note),
    );
    // the ranges the rows of a table with a refresh policy were read by (refresh_ranges.rs)
    if let Some(prior) = &prior {
        for k in &kept {
            if let Some(st) = State::of(&prior.snapshot.notes, &k.from, k.table.row_count()) {
                notes.push(st.note(&k.table.name)?);
            }
        }
    }
    for l in &loaded {
        if let Some((_, state)) = &l.ranges {
            notes.push(state.note(&l.name)?);
        }
    }
    // the tables whose rows were read back, not from their source: they keep their own time
    if let Some(prior) = prior.as_ref().or(previous.as_ref()) {
        let times = TableTimes::of(&prior.snapshot);
        let older: serde_json::Map<String, Value> = kept
            .iter()
            .map(|k| (&k.table.name, &k.from))
            .chain(loaded.iter().filter(|l| l.reused).map(|l| (&l.name, &l.name)))
            .map(|(n, from)| (n.clone(), json!(times.get(from))))
            .collect();
        let text = Value::Object(older).to_string();
        if text != "{}" && text.len() <= MAX_NOTE_BYTES {
            notes.push((OLDER_NOTE.into(), text));
        }
    }
    let mut came = serde_json::Map::new();
    for t in &model.tables {
        let (ranges, parts) = match loaded.iter().find(|l| l.name == t.name) {
            Some(l) if l.origin == "m" => (l.ranges.is_some(), l.parts.clone()),
            Some(_) => continue,
            None => match kept
                .iter()
                .find(|k| k.table.name == t.name && k.table.origin != "dax")
            {
                Some(k) => (k.table.origin == RANGES, held_parts(&k.from, k.table.row_count())),
                None => continue,
            },
        };
        came.insert(t.name.clone(), crate::kept_rows::entry(model, t, ranges, &parts));
    }
    notes.extend(crate::kept_rows::note(came));
    let renamed: Vec<(String, String)> = kept
        .iter()
        .map(|k| (k.from.clone(), k.table.name.clone()))
        .collect();
    let mut tables: Vec<StoredTable> = kept.into_iter().map(|k| k.table).collect();
    for l in &loaded {
        let Some(t) = model.tables.iter().find(|t| t.name == l.name) else {
            continue;
        };
        tables.push(StoredTable {
            name: l.name.clone(),
            fingerprint: stored_fingerprint(model, t, l.ranges.is_some()),
            origin: if l.ranges.is_some() { RANGES } else { l.origin }.into(),
            columns: l.columns.clone(),
        });
    }
    // what `model.data_state` says of the tables without reading their rows (kept_data.rs)
    let mut sign_ins =
        crate::kept_data::SignIns::of(prior.as_ref().map_or(&[], |p| p.snapshot.notes.as_slice()))?;
    sign_ins.rename(&renamed);
    for l in loaded.iter().filter(|l| !l.reused) {
        if let Some(t) = model.tables.iter().find(|t| t.name == l.name) {
            sign_ins.record(s, &l.name, &crate::kept_data::families(s, t));
        }
    }
    notes.extend(
        [
            crate::kept_data::tables_note(tables.iter().map(|t| (t.name.as_str(), t.fingerprint))),
            sign_ins.note(|n| tables.iter().any(|t| t.name == n)),
            crate::newest_rows::computed_note(model),
        ]
        .into_iter()
        .filter(|(_, v)| v.len() <= MAX_NOTE_BYTES),
    );
    let snap = Snapshot {
        refreshed_at: refreshed_at.clone(),
        producer: format!("bicraft {}", env!("CARGO_PKG_VERSION")),
        notes,
        tables,
    };
    s.tell_writing(crate::Writing::File);
    let packed = stoppable(|| crate::refresh_rows::packed(s, &snap)).map_err(unrefreshed)?;
    // (gone again when nothing comes to be in it)
    let made = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .map(|dir| bicraft_env::files::create_dirs(dir).map_err(|e| format!("{}: {e}", dir.display())));
    let _made = made.transpose()?;
    if s.is_cancelled() {
        return Err(format!("nothing was refreshed: {}", crate::CANCELLED));
    }
    // never without a .gitignore that covers it, and readable by its owner only
    let git = crate::kept_data::keep_out_of_git(&path, s.server_config().map(crate::ServerConfig::root))?;
    // up to 0.14 the temporary file had this name: a refresh that was stopped left it
    let _ = std::fs::remove_file(path.with_extension("bin.tmp"));
    bicraft_env::files::replace_private_by(&path, |f| packed.write_to(f)).map_err(|e| {
        format!(
            "{}: {}; the data of the last refresh is kept",
            path.display(),
            bicraft_env::files::explain(&e)
        )
    })?;
    bicraft_env::deadline::placed();

    let queried = loaded.iter().filter(|l| l.origin == "m");
    let mut warnings = crate::pbix_struct::binary_columns_blank(model, queried.map(|l| l.name.as_str()));
    warnings.extend(policy_warnings);
    warnings.extend(unread);
    warnings.extend(shelf.told());
    warnings.extend(incomplete(&not_computed));
    warnings.extend(git);
    if s.dirty {
        warnings.push(
            "the model has unsaved edits: the refreshed data matches them, save the project so it matches \
             the files too"
                .into(),
        );
    }
    let report: Vec<Value> = loaded
        .iter()
        .map(|l| {
            let mut v = json!({
                "table": l.name,
                "origin": l.origin,
                "rows": rows(&l.columns),
                "columns": l.columns.len(),
                "ms": l.millis,
                "statements": l.statements,
                "reused": l.reused,
            });
            if let Some((job, state)) = &l.ranges {
                v["policy"] = job.report(state);
            }
            v
        })
        .collect();
    let reused: Vec<&str> = loaded
        .iter()
        .filter(|l| l.reused)
        .map(|l| l.name.as_str())
        .collect();
    let mut out = json!({
        "path": path.display().to_string(),
        "refreshed_at": refreshed_at,
        "bytes": packed.len(),
        "tables": report,
        "kept": snap.tables.len().saturating_sub(loaded.len()),
        "reused": reused,
        "new_tables": new_tables,
        "parallel_loads": width,
        "written": true,
        "skipped": skipped,
        "not_computed": not_computed,
        "connectors": conns.names(),
        "elapsed_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "warnings": warnings,
        "policy_not_applied": policy_not_applied,
    });
    // The DAX evaluator reads the new snapshot from the next command on.
    s.refresh = Default::default();
    if let Some(p) = source_rels {
        if !p.is_empty() {
            let applied = crate::edit::apply(s, &json!({}), |m| {
                crate::relationship_source::apply(m, &p);
                Ok(crate::edit::Edit::new(json!({})))
            });
            if let Err(e) = applied
                && let Some(w) = out.get_mut("warnings").and_then(Value::as_array_mut)
            {
                w.push(json!(format!(
                    "the relationships from the sources were not changed: {e}"
                )));
            }
        }
        out["source_relationships"] = p.json();
    }
    Ok(out)
}

#[cfg(test)]
#[path = "refresh_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "refresh_snowflake_tests.rs"]
pub(crate) mod snowflake_tests;
