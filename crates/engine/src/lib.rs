//! L5: the session and its commands. Everything the tool can do is a [`Command`]; the CLI and the
//! MCP server only translate their inputs into [`Session::execute`] calls, so both always behave
//! the same.
//!
//! Model edits (`table.*`, `column.*`, `measure.*`, `relationship.*`, `role.*`) validate every DAX
//! expression they introduce against the model as it would be after the edit, and are rejected
//! unless it binds (or the params say `"force": true`). `file.save` / `file.save_as` /
//! `project.new` write the model through the format crates.
//!
//! Report edits (`report.*`, `page.*`, `visual.*`) work on the report `file.open` read next to
//! the model; visual fields are resolved against the model. PBIP projects save it as PBIR.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod about;
mod activedirectory;
mod aggs_derive;
mod amazonathena;
mod amazons3;
mod analyze;
mod auto_date;
mod azstorage;
pub mod batch_refs;
mod bigquery;
mod bookmarks;
mod bound_values;
mod builtin_visuals;
pub mod bvis;
mod cache_abf;
mod calc_group;
mod calendar_order;
mod call_scope;
mod canvas_edit;
mod cdm;
mod cdm_manifest;
mod chart_events;
pub mod chart_pack;
mod citest;
mod citest_dax;
mod citest_layout;
mod citest_loc;
mod citest_out;
mod citest_rules;
mod citest_spec;
mod citest_yaml;
mod clickhouse;
mod clock;
mod cloud_tokens;
mod command_listing;
mod command_ui;
mod commands;
mod computed_rows;
mod contrast;
mod convert;
mod copilot;
mod cosmosdb;
mod credentials_kept;
mod custom_visual_roles;
mod custom_visuals;
mod datasrc;
mod date_axis;
mod date_table;
mod date_table_gen;
mod dax_define;
mod dax_queries;
mod dax_quick;
mod dax_rename;
mod db2;
mod deltasharing;
mod desktop_defaults;
mod desktop_open;
mod diagram_layout;
mod diff;
mod direct_query;
mod direction;
mod disk;
mod edit;
mod editor_settings;
mod envprofile;
mod exasol;
mod export_data;
mod export_pdf;
mod export_windows;
mod fhir;
mod field_param_queries;
mod field_swap;
mod file_advice;
mod filter_edit;
mod filter_pane_format;
mod filter_relative;
mod format_painter;
mod get_data;
mod google_analytics;
mod google_sheets;
mod groups;
mod hana;
mod heat_grid;
mod hierarchy;
mod hierarchy_set;
mod history;
mod history_merge;
mod history_parts;
mod hive;
mod icons;
mod identity;
mod images;
mod import;
mod inferred_types;
mod interact;
mod kept_data;
mod kept_here;
mod kept_rows;
mod kusto;
mod label_contrast;
mod layout;
mod lineage;
mod live_refresh;
mod m_assist;
mod m_error_context;
mod m_export;
mod macro_file;
mod macro_record;
mod macro_run;
mod macros;
mod map_outlines;
mod measure_advice;
mod measure_clip;
mod measure_template;
mod merge;
mod merge_check;
mod merge_names;
mod merge_package;
mod merge_project;
mod model_data;
mod model_doc;
mod model_doc_render;
mod model_get;
mod model_lint;
mod model_lint_roles;
mod model_props;
mod model_structure;
mod motifs;
mod mquery;
mod mysql;
mod netezza;
pub mod network;
mod newest_rows;
mod not_found;
mod obs;
mod opensearch;
mod optimize;
mod oracle;
mod own_language;
mod packed_rows;
mod page_ground;
mod param_values;
mod parameters;
mod params;
mod partition;
mod paths;
mod patterns;
mod pbids;
mod pbix_new;
mod pbix_struct;
mod perf;
mod perspective_edit;
mod perspectives;
mod point_filter;
mod postgres;
mod preview;
#[doc(hidden)]
pub use preview::fuzz;
mod fetched;
mod query_alias;
mod query_by_example;
mod query_check;
mod query_combine;
mod query_deps;
mod query_detect;
mod query_diagnose;
mod query_diagnostics;
mod query_expand;
mod query_export;
mod query_folding;
mod query_function;
mod query_groups;
mod query_histogram;
mod query_preview;
mod query_profile;
mod query_step_diff;
mod query_steps;
mod query_transforms;
mod quick;
mod rdl_outline;
mod read_rows;
pub mod readers;
mod ready_scripts;
mod recalc;
mod recovery;
mod redact;
mod redact_audit;
mod redact_find;
mod redact_known;
mod redact_m;
mod redact_patch;
mod redact_plain;
mod redact_rows;
mod redact_sql;
mod redact_strip;
mod redact_values;
mod redact_wide;
mod refresh;
mod refresh_cache;
mod refresh_cached;
mod refresh_info;
mod refresh_kept;
mod refresh_parallel;
mod refresh_pbix;
mod refresh_policy;
mod refresh_ranges;
mod refresh_rows;
mod refresh_scope;
mod refresh_table;
mod refs;
mod refusal;
mod relationship_autodetect;
mod relationship_match;
mod relationship_review;
mod relationship_set;
mod relationship_source;
mod remove_refs;
mod rename_inferred;
mod rename_refs;
mod render;
mod repair_hints;
mod replace_dax;
mod report;
mod report_apply;
mod report_checks;
mod report_fix;
mod report_lint;
mod report_measures;
mod report_measures_bind;
mod report_repair;
mod report_settings;
mod report_targets;
mod report_twins;
mod resourcegraph;
mod rich;
mod role_manage;
mod role_metadata;
mod role_permission;
mod role_values;
mod roles;
mod row_selectors;
mod row_slots;
mod salesforce;
mod sandbox;
mod save;
mod scripting;
mod see_records;
mod server_limits;
mod set_properties;
mod shape_map_keys;
mod shape_maps;
mod shared;
pub mod signin;
mod slicer_sync;
mod smartsheet;
mod snapshot;
mod source_settings;
mod sources;
mod sources_shared;
mod sparklines;
pub mod spec_visual;
mod sqlserver;
mod starburst;
mod storage_mode;
mod storage_stats;
mod synonyms;
pub mod table_pack;
mod take_changes;
mod template;
mod theme;
mod theme_edit;
mod tmdl_effects;
mod tmdl_nested;
mod tmdl_script;
mod translations;
mod translations_io;
mod turn;
mod turn_left;
mod turn_rules;
mod turn_state;
mod udf;
mod udf_quick;
mod udf_refs;
mod ui_lang;
mod unread;
mod untold_sizes;
mod usage;
mod usage_report;
mod user_aggs;
mod value_styles;
mod value_styles_apply;
pub mod view_drawings;
mod visual_analyze;
mod visual_calcs;
mod visual_catalog;
mod visual_conditional;
mod visual_data;
mod visual_extras;
mod visual_fields;
mod visual_project;
mod visual_props;
mod visual_rows;
pub mod visual_runtime;
mod visual_series;
mod visual_states;
mod visual_type_names;
mod visual_versions;
mod vpax;
pub mod watch;
mod webdata;
mod workbook_import;
mod write_memory;
mod xmla;

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};

use bicraft_model::SemanticModel;
use bicraft_opc::Package;
use bicraft_scan::pool::Once as _;
use serde::Serialize;
use serde_json::Value;

pub use about::licenses_text;
pub use activedirectory::ActiveDirectoryCredentials;
pub use amazonathena::AmazonAthenaCredentials;
pub use amazons3::AmazonS3Credentials;
pub use azstorage::AzStorageCredentials;
pub use bicraft_amazons3::Settings as AmazonS3Settings;
pub use bicraft_athena::Settings as AmazonAthenaSettings;
pub use bicraft_azstorage::Settings as AzStorageSettings;
pub use bicraft_bigquery::{Settings as BigQuerySettings, Token as BigQueryToken};
pub use bicraft_clickhouse::{
    Credential as ClickHouseCredential, Password as ClickHousePassword, Settings as ClickHouseSettings,
};
pub use bicraft_cosmosdb::Settings as CosmosDbSettings;
pub use bicraft_data::reach::keep_off_this_machine;
pub use bicraft_databricks::Token as DatabricksToken;
pub use bicraft_db2::{Credential as Db2Credential, Password as Db2Password, Settings as Db2Settings};
pub use bicraft_deltasharing::Settings as DeltaSharingSettings;
pub use bicraft_exasol::{
    Credential as ExasolCredential, Password as ExasolPassword, Settings as ExasolSettings,
};
pub use bicraft_fhir::Settings as FhirSettings;
pub use bicraft_hana::{Credential as HanaCredential, Password as HanaPassword, Settings as HanaSettings};
pub use bicraft_hive::{Credential as HiveCredential, Password as HivePassword, Settings as HiveSettings};
pub use bicraft_kusto::{Settings as KustoSettings, Token as KustoToken};
pub use bicraft_ldap::{
    Credential as ActiveDirectoryCredential, Password as ActiveDirectoryPassword,
    Settings as ActiveDirectorySettings,
};
pub use bicraft_mysql::{
    Credential as MySqlCredential, Password as MySqlPassword, Settings as MySqlSettings,
};
pub use bicraft_opensearch::Settings as OpenSearchSettings;
pub use bicraft_oracle::{
    Credential as OracleCredential, Password as OraclePassword, Settings as OracleSettings,
};
pub use bicraft_postgres::{Credential as PgCredential, Password as PgPassword, Settings as PgSettings};
pub use bicraft_report;
pub use bicraft_report::Report;
pub use bicraft_resourcegraph::{Settings as ResourceGraphSettings, Token as ResourceGraphToken};
pub use bicraft_salesforce::{Settings as SalesforceSettings, Token as SalesforceToken};
/// From now on a long question leaves a processor to those that come beside it: a server's.
pub use bicraft_scan::pool::share as share_processors;
pub use bicraft_snowflake::{Token as SnowflakeToken, token_from_env as snowflake_token_from_env};
pub use bicraft_sqlserver::{Credential as SqlCredential, Password as SqlPassword, Settings as SqlSettings};
pub use bicraft_trino::{
    Credential as StarburstCredential, Password as StarburstPassword, Settings as StarburstSettings,
};
pub use bicraft_xmla::{Credential as XmlaCredential, Secret as XmlaSecret, Settings as XmlaSettings};
pub use bigquery::BigQueryCredentials;
/// Gives back to the system the memory that questions have freed and that the allocator keeps, thread by
/// thread, for the next ones: for when nobody asks any more ([`bicraft_mem::set_give_back`] says how).
pub fn give_back_memory() {
    bicraft_scan::pool::on_each_worker(bicraft_mem::give_back);
    bicraft_mem::give_back();
}

pub use call_scope::{
    AuthorScope, CancelScope, LanguageScope, ServedRoles, ServedScope, author, cancel_with, reader_language,
    served_now, served_roles, stop_with,
};
pub use clickhouse::ClickHouseCredentials;
pub use clock::{
    LocalClock, MAX_OFFSET_MINUTES, OffsetFn, UtcFn, local_clock, set_local_clock, set_utc_clock, utc_now_ms,
};
pub use cloud_tokens::CloudTokens;
pub use command_listing::command_listing;
pub use command_ui::{At, Caller, Kind, Menu, Need, Obj, Param, Place, Tab, UI_SHORTCUTS};
pub use commands::COMMANDS;
pub use cosmosdb::CosmosDbCredentials;
pub use db2::Db2Credentials;
pub use deltasharing::DeltaSharingTokens;
pub use desktop_open::{DESKTOP_EXTENSIONS, DesktopTarget, ExternalOpener, Opener, open_with_default_app};
pub use exasol::ExasolCredentials;
pub use export_data::{
    MAX_EXPORT_RETURN_BYTES, ROLES_HIDE_EXPORT, VIEW_CONVERT, VIEW_EXPORTS, VIEW_REDACT, ViewExport,
    is_view_export, view_export_request,
};
pub use fhir::FhirTokens;
pub use file_advice::advised as advised_about_file;
pub use google_analytics::GoogleAnalyticsCredentials;
pub use google_sheets::GoogleSheetsCredentials;
pub use hana::HanaCredentials;
pub use history::{DEFAULT_MAX_BYTES, DEFAULT_MAX_STEPS, Edits, HistoryLimits};
pub use hive::HiveCredentials;
pub use images::SnapshotAsset;
pub use interact::{Interactions, ViewAs};
pub use kusto::KustoTokens;
pub use live_refresh::LiveFor;
pub use mysql::MySqlCredentials;
pub use netezza::NetezzaCredentials;
pub use obs::{EngineGauges, SecuredGauge, engine_gauges};
pub use opensearch::OpenSearchCredentials;
pub use oracle::OracleCredentials;
pub use postgres::{DataVirtualityCredentials, PgCredentials, VerticaCredentials};
pub use recovery::{
    DEFAULT_MAX_JOURNAL_BYTES, PendingEdits, RECOVERY_DIR_ENV, RecoveryConfig, Replay, recovery_held,
    recovery_offers,
};
pub use refresh::{CONNECTORS, SNAPSHOT_FILE, SnowflakeTokenSource, TokenSource, token_from_env};
pub use resourcegraph::ResourceGraphTokens;
pub use salesforce::SalesforceTokens;
pub use sandbox::{
    Access, Effect, PathKind, PathParam, Refusal, SERVER_NETWORK_ENV, SERVER_ROOT_ENV, ServerConfig,
    ServerPolicy, server_policy,
};
pub use shared::{SharedFn, runs_shared, shared_fn};
pub use smartsheet::SmartsheetCredentials;
pub use snapshot::{SNAPSHOT_VERSION, SnapshotLimits, SnapshotStamp};
pub use source_settings::{PRIVACY_KINDS, PrivacyLevel, UserPrivacy};
pub use sources_shared::SharedSources;
pub use sqlserver::SqlCredentials;
pub use starburst::StarburstCredentials;
pub use take_changes::is_clash;
pub use ui_lang::{SUPPORTED_LANGUAGES, UiLanguage};
pub use xmla::XmlaCredentials;

/// What `file.open` loaded.
#[derive(Debug, Clone)]
pub enum Source {
    /// PBIX or PBIT package.
    Package { path: PathBuf, package: Package },
    /// PBIP project folder.
    Project {
        path: PathBuf,
        project: bicraft_pbip::Project,
    },
    /// Standalone `model.bim`.
    Bim { path: PathBuf },
}

#[derive(Debug, Default)]
pub struct Session {
    pub source: Option<Source>,
    pub model: Option<SemanticModel>,
    /// Why `model` is empty although a file is open (e.g. binary PBIX model), for messages.
    pub model_error: Option<String>,
    /// The model has edits that are not saved to `source` yet (always true for a `model.new`
    /// model until it is saved).
    pub dirty: bool,
    /// The open file's report (pages and visuals), when it has one that could be read.
    pub report: Option<Report>,
    /// Why `report` is empty although a file is open, for messages. Never fatal: the model stays
    /// usable.
    pub report_error: Option<String>,
    /// The report has edits that are not saved yet.
    pub report_dirty: bool,
    /// The model diagram (`DiagramLayout` / `diagramLayout.json`): the open file's, read by
    /// `file.open`, as edited by `diagram.move`; `None`: no layout (`diagram_layout.rs`). Undone
    /// with the model; an edit makes the model dirty (the layout is saved with it).
    pub diagram_layout: Option<String>,
    /// The model's editor settings (a PBIP's `.pbi/editorSettings.json` text, as read by
    /// `file.open` and edited by `model.set`'s relationship options; `editor_settings.rs`). Undone
    /// with the model; an edit makes the model dirty. A PBIX keeps them in its `Settings` part.
    pub editor_settings: Option<String>,
    /// `Some(r)`: at [`Session::revision`] `r` the unsaved edits are only Data load options
    /// (`model.set`'s relationship options and parallel loading), which a PBIX refresh applies
    /// without refusing them as unsaved edits; they stay unsaved until a save. Any later change
    /// moves the revision on, so the edits count as model edits again
    /// (`model_props::unsaved_options_only`).
    pub options_only: Option<u64>,
    /// Bumped by one after every successful command that may have changed the session (model,
    /// report, source, dirty flags); read-only commands leave it alone. Watchers (the live viewer)
    /// compare it to know when to refresh.
    pub revision: u64,
    /// The last command [`Session::execute`] ran, successful or not.
    pub last_command: Option<LastCommand>,
    /// The only folder Power Query `File.Contents` may read when partition data is loaded
    /// (structural PBIX saves, `table.import`, the viewer). `None` (the default): no file
    /// access. Set explicitly with a command's `data_root` parameter; `file.open` resets it.
    pub data_root: Option<PathBuf>,
    /// Why the last refresh loaded nothing, as the visuals without data say it; `None` after one that did.
    pub(crate) refresh_failed: Option<&'static str>,
    /// UI language of the generated visual text in [`Session::snapshot`] and `report.render`
    /// (auto titles, "(Blank)", "Total", …; M10.2). en-US by default; `view.set_language` sets
    /// it, `file.open` keeps it.
    pub ui_language: UiLanguage,
    /// The culture whose model translations (captions) [`Session::snapshot`] and `report.render`
    /// show (M10.4); `view.set_culture` sets it, `file.open` keeps it. `None`: stored names.
    pub display_culture: Option<String>,
    /// The date and time the DAX evaluator's `TODAY()`/`NOW()` and relative date filters use
    /// (days since 1899-12-30, the fraction is the time of day); `None`: the clock, in the local
    /// time of the process's clock ([`set_local_clock`]; UTC by default).
    /// `view.set_as_of` sets it; `report.render` and `dax.evaluate` take an `as_of` parameter.
    pub as_of: Option<f64>,
    /// An explicit file a PBIP project's stored data is read from instead of its own
    /// `.pbi/cache.abf` (`file.open {cache_abf}`, `file.set_cache_abf`; `cache_abf.rs`). Read-only:
    /// never written or copied. `file.open` resets it.
    pub cache_abf: Option<PathBuf>,
    /// The storage statistics of the `.vpax` file the session's new model was read from
    /// (`readers.rs`): `model.storage_stats` shows them while that model is not saved to a file
    /// (`source` is `None`). `file.open` and `model.new` reset it.
    pub vpax_statistics: Option<serde_json::Value>,
    /// What the reader of the file the session's model was read from left out or remarked
    /// (`readers.rs`: a `.vpax`, `.pbids`, M text, `.pqt`, Dataflow or CDM file): the snapshot's
    /// `import`, also once the model is saved. `file.open` and `model.new` reset it.
    pub import_notes: Option<serde_json::Value>,
    /// How `file.open_in_desktop` hands the saved file to the OS (`desktop_open.rs`). `None`
    /// (the default): [`open_with_default_app`]. Tests inject one so nothing is launched.
    pub external_opener: Option<ExternalOpener>,
    /// Where `report.print` writes its PDF when no `out` is given (`export_pdf.rs`). `None` (the
    /// default): this user's own in the system's temporary folder. Tests give one of their own.
    pub print_dir: Option<PathBuf>,
    /// The live viewer's reader state (`interact.rs`): slicer selections, the data-point
    /// selection, the page shown. [`Session::snapshot`] shows the report under it; it is never
    /// saved. `view.interact` changes it.
    pub interactions: Interactions,
    /// Where `model.refresh` gets the Databricks token when it is allowed to run that connector
    /// (`refresh.rs`). `None` (the default): the environment variable `BICRAFT_DATABRICKS_TOKEN`.
    /// The token is read once per refresh, when the first request is made, and never stored.
    pub token_source: Option<TokenSource>,
    /// Where `model.refresh` gets the Snowflake token when it is allowed to run that connector
    /// (`refresh.rs`). `None` (the default): `BICRAFT_SNOWFLAKE_TOKEN`, else the file
    /// `BICRAFT_SNOWFLAKE_TOKEN_FILE` names. Read once per refresh, at the first request; never stored.
    pub snowflake_token_source: Option<SnowflakeTokenSource>,
    /// Snowflake and Databricks tokens by host for this session (`source.credentials {kind:
    /// snowflake | databricks}`, `cloud_tokens.rs`), asked before `token_source` and
    /// `snowflake_token_source`: in memory only, never saved, journaled or returned.
    pub cloud_tokens: CloudTokens,
    /// Credentials of SQL Server sources for this session (`source.credentials`, `sqlserver.rs`):
    /// in memory only, never saved, journaled or returned.
    pub sql_credentials: SqlCredentials,
    /// Credentials of web sources (`Web.Contents`, `OData.Feed`, `SharePoint.*`) by URL prefix
    /// (`source.credentials {kind: web}`, `source_settings.rs`): in memory only, never saved,
    /// journaled or returned.
    pub web_credentials: bicraft_webdata::auth::Store,
    /// The user's privacy levels of data sources (`source.privacy`) and their confirmation of a
    /// file's option to ignore them (`source.firewall`), `source_settings.rs`: in memory, never
    /// read from or saved with a file; `file.open` and `model.new` keep the levels.
    pub privacy: source_settings::UserPrivacy,
    /// Sign-ins to data sources with an organizational account (`source.sign_in`, `signin.rs`):
    /// their access tokens in memory, their refresh tokens also in the user's credential store
    /// when remembered; never saved with the model, journaled or returned.
    pub sign_ins: signin::SignIns,
    /// How the SQL Server connector connects; `None` (the default): [`SqlSettings::from_env`]
    /// (`BICRAFT_SQLSERVER_CA_FILE`, `BICRAFT_SQLSERVER_TRUST_SERVER_CERTIFICATE`).
    pub sql_settings: Option<SqlSettings>,
    /// Idle SQL Server connections the session's connectors hand to each other
    /// (`bicraft_data::pool`), so the evaluations of one visual log in once.
    pub(crate) sql_pool: bicraft_sqlserver::Pool,
    /// Credentials of PostgreSQL sources for this session (`source.credentials {kind:
    /// postgresql}`, `postgres.rs`): in memory only, never saved, journaled or returned.
    pub pg_credentials: PgCredentials,
    /// How the PostgreSQL connector connects; `None` (the default): [`PgSettings::from_env`]
    /// (`BICRAFT_POSTGRESQL_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`, `_ENCRYPT`).
    pub pg_settings: Option<PgSettings>,
    /// Idle PostgreSQL connections the session's connectors hand to each other (`pool.rs` of
    /// `bicraft-postgres`), so the evaluations of one visual sign in once.
    pub(crate) pg_pool: bicraft_postgres::Pool,
    /// Credentials of MySQL sources for this session (`source.credentials {kind: mysql}`,
    /// `mysql.rs`): in memory only, never saved, journaled or returned.
    pub mysql_credentials: MySqlCredentials,
    /// How the MySQL connector connects; `None` (the default): [`MySqlSettings::from_env`]
    /// (`BICRAFT_MYSQL_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`, `_ENCRYPT`).
    pub mysql_settings: Option<MySqlSettings>,
    /// Idle MySQL connections the session's connectors hand to each other
    /// (`bicraft_data::pool`), so the evaluations of one visual sign in once.
    pub(crate) mysql_pool: bicraft_mysql::Pool,
    /// Credentials of MariaDB sources for this session (`source.credentials {kind: mariadb}`,
    /// `mysql.rs`; MariaDB runs over the MySQL connector's client, its `mysql_settings` and
    /// `mysql_pool`): in memory only, never saved, journaled or returned.
    pub mariadb_credentials: MySqlCredentials,
    /// Credentials of Vertica sources for this session (`source.credentials {kind: vertica}`,
    /// `postgres.rs`; Vertica runs over the PostgreSQL connector's client, its `pg_settings` and
    /// `pg_pool`): in memory only, never saved, journaled or returned.
    pub vertica_credentials: VerticaCredentials,
    /// Credentials of Data Virtuality sources for this session (`source.credentials {kind:
    /// datavirtuality}`, `postgres.rs`; Data Virtuality runs over the PostgreSQL connector's client,
    /// its `pg_settings` and `pg_pool`): in memory only, never saved, journaled or returned.
    pub datavirtuality_credentials: DataVirtualityCredentials,
    /// Credentials of IBM Db2 sources for this session (`source.credentials {kind: db2}`,
    /// `db2.rs`): in memory only, never saved, journaled or returned.
    pub db2_credentials: Db2Credentials,
    /// How the Db2 connector connects; `None` (the default): [`Db2Settings::from_env`]
    /// (`BICRAFT_DB2_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`).
    pub db2_settings: Option<Db2Settings>,
    /// Credentials of IBM Informix sources for this session (`source.credentials {kind:
    /// informix}`, `db2.rs`; Informix runs over the Db2 connector's DRDA client and its
    /// `db2_settings`): in memory only, never saved, journaled or returned.
    pub informix_credentials: Db2Credentials,
    /// Credentials of SAP HANA sources for this session (`source.credentials {kind: saphana}`,
    /// `hana.rs`): in memory only, never saved, journaled or returned.
    pub hana_credentials: HanaCredentials,
    /// How the SAP HANA connector connects; `None` (the default): [`HanaSettings::from_env`]
    /// (`BICRAFT_SAPHANA_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`, `_ENCRYPT`).
    pub hana_settings: Option<HanaSettings>,
    /// Credentials of ClickHouse sources for this session (`source.credentials {kind:
    /// clickhouse}`, `clickhouse.rs`), by host: in memory only, never saved, journaled or
    /// returned.
    pub clickhouse_credentials: ClickHouseCredentials,
    /// How the ClickHouse connector connects; `None` (the default):
    /// [`ClickHouseSettings::from_env`] (`BICRAFT_CLICKHOUSE_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`,
    /// `_ENCRYPT`).
    pub clickhouse_settings: Option<ClickHouseSettings>,
    /// The Google BigQuery access token of this session (`source.credentials {kind: bigquery}`,
    /// `bigquery.rs`): in memory only, never saved, journaled or returned.
    pub bigquery_credentials: BigQueryCredentials,
    /// How the BigQuery connector reaches the API; `None` (the default):
    /// [`BigQuerySettings::from_env`] (`BICRAFT_BIGQUERY_API_ROOT`).
    pub bigquery_settings: Option<BigQuerySettings>,
    /// The Google Sheets access token of this session (`source.credentials {kind:
    /// googlesheets}`, `google_sheets.rs`): in memory only, never saved, journaled or returned.
    pub google_sheets_credentials: GoogleSheetsCredentials,
    /// The Google Drive API root the Google Sheets connector exports through; `None` (the
    /// default): `BICRAFT_GOOGLE_SHEETS_API_ROOT`, else Google's.
    pub google_sheets_api_root: Option<String>,
    /// The Google Analytics access token of this session (`source.credentials {kind:
    /// googleanalytics}`, `google_analytics.rs`): in memory only, never saved, journaled or returned.
    pub google_analytics_credentials: GoogleAnalyticsCredentials,
    /// The Admin and Data API roots the Google Analytics connector reads; `None` (the default):
    /// `BICRAFT_GOOGLE_ANALYTICS_ADMIN_ROOT` and `_DATA_ROOT`, else Google's.
    pub google_analytics_roots: Option<(String, String)>,
    /// The Smartsheet access token of this session (`source.credentials {kind: smartsheet}`,
    /// `smartsheet.rs`): in memory only, never saved, journaled or returned.
    pub smartsheet_credentials: SmartsheetCredentials,
    /// The US and EU API roots the Smartsheet connector reads; `None` (the default): Smartsheet's.
    pub smartsheet_roots: Option<(String, String)>,
    /// Access tokens of Azure Data Explorer clusters for this session (`source.credentials {kind:
    /// kusto}`, `kusto.rs`), by cluster: in memory only, never saved, journaled or returned.
    pub kusto_tokens: KustoTokens,
    /// How the Azure Data Explorer connector connects; `None` (the default):
    /// [`KustoSettings::from_env`] (`BICRAFT_KUSTO_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`,
    /// `_ENCRYPT`).
    pub kusto_settings: Option<KustoSettings>,
    /// Credentials of Analysis Services endpoints for this session (`source.credentials {kind:
    /// analysisservices}`, `xmla.rs`), by endpoint URL: in memory only, never saved, journaled or
    /// returned.
    pub xmla_credentials: XmlaCredentials,
    /// How the Analysis Services connector connects; `None` (the default):
    /// [`XmlaSettings::from_env`] (`BICRAFT_ANALYSISSERVICES_CA_FILE`,
    /// `_TRUST_SERVER_CERTIFICATE`).
    pub xmla_settings: Option<XmlaSettings>,
    /// Credentials of AtScale XMLA endpoints for this session (`source.credentials {kind:
    /// atscale}`, `xmla.rs`), by endpoint URL: in memory only, never saved, journaled or returned.
    /// The AtScale connector connects as the Analysis Services one does (`xmla_settings`).
    pub atscale_credentials: XmlaCredentials,
    /// Access tokens of Salesforce orgs for this session (`source.credentials {kind:
    /// salesforce}`, `salesforce.rs`), by login URL: in memory only, never saved, journaled or
    /// returned.
    pub salesforce_tokens: SalesforceTokens,
    /// How the Salesforce connector reaches the API; `None` (the default):
    /// [`SalesforceSettings::default`].
    pub salesforce_settings: Option<SalesforceSettings>,
    /// Credentials of Azure Storage accounts for this session (`source.credentials {kind:
    /// azurestorage}`, `azstorage.rs`), by account: in memory only, never saved, journaled or
    /// returned.
    pub azstorage_credentials: AzStorageCredentials,
    /// How the Azure Blob Storage and Data Lake connector connects; `None` (the default):
    /// [`AzStorageSettings::from_env`] (`BICRAFT_AZURE_STORAGE_CA_FILE`,
    /// `_TRUST_SERVER_CERTIFICATE`, `_ENCRYPT`).
    pub azstorage_settings: Option<AzStorageSettings>,
    /// Keys of Azure Cosmos DB accounts for this session (`source.credentials {kind: cosmosdb}`,
    /// `cosmosdb.rs`), by account: in memory only, never saved, journaled or returned.
    pub cosmosdb_credentials: CosmosDbCredentials,
    /// How the Azure Cosmos DB connector connects; `None` (the default):
    /// [`CosmosDbSettings::from_env`] (`BICRAFT_COSMOSDB_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`,
    /// `_ENCRYPT`).
    pub cosmosdb_settings: Option<CosmosDbSettings>,
    /// Credentials of Active Directory forests for this session (`source.credentials {kind:
    /// activedirectory}`, `activedirectory.rs`), by the domain the queries name: in memory only,
    /// never saved, journaled or returned.
    pub activedirectory_credentials: ActiveDirectoryCredentials,
    /// How the Active Directory connector connects; `None` (the default):
    /// [`ActiveDirectorySettings::from_env`] (`BICRAFT_ACTIVEDIRECTORY_SECURITY`, `_CA_FILE`,
    /// `_TRUST_SERVER_CERTIFICATE`, `_SERVERS`).
    pub activedirectory_settings: Option<ActiveDirectorySettings>,
    /// The access token for Azure Resource Graph entered for this session
    /// (`source.credentials {kind: resourcegraph}`, `resourcegraph.rs`): in memory only, never
    /// saved, journaled or returned.
    pub resourcegraph_tokens: ResourceGraphTokens,
    /// How the Azure Resource Graph connector connects; `None` (the default):
    /// [`ResourceGraphSettings::from_env`] (`BICRAFT_RESOURCE_GRAPH_ENDPOINT`, `_CA_FILE`,
    /// `_TRUST_SERVER_CERTIFICATE`, `_ENCRYPT`).
    pub resourcegraph_settings: Option<ResourceGraphSettings>,
    /// Where the OData connector sends Microsoft Graph's requests (Outlook Calendar), an http or
    /// https URL standing for `https://graph.microsoft.com/v1.0/`; `None` (the default):
    /// Microsoft's service. Tests point it at a scripted server.
    pub graph_root: Option<String>,
    /// Access keys of Amazon S3 sources for this session (`source.credentials {kind: amazons3}`,
    /// `amazons3.rs`), by bucket URL: in memory only, never saved, journaled or returned.
    pub amazons3_credentials: AmazonS3Credentials,
    /// How the Amazon S3 connector connects; `None` (the default): [`AmazonS3Settings::from_env`]
    /// (`BICRAFT_AMAZON_S3_ENDPOINT`, `_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`, `_ENCRYPT`).
    pub amazons3_settings: Option<AmazonS3Settings>,
    /// Access keys of Amazon Athena DSNs for this session (`source.credentials {kind:
    /// amazonathena}`, `amazonathena.rs`), by DSN: in memory only, never saved, journaled or
    /// returned.
    pub amazonathena_credentials: AmazonAthenaCredentials,
    /// How the Amazon Athena connector connects; `None` (the default):
    /// [`AmazonAthenaSettings::from_env`] (`BICRAFT_AMAZON_ATHENA_ODBC_INI`, `_CA_FILE`,
    /// `_TRUST_SERVER_CERTIFICATE`, `_ENCRYPT`).
    pub amazonathena_settings: Option<AmazonAthenaSettings>,
    /// Bearer tokens of Delta Sharing servers for this session (`source.credentials {kind:
    /// deltasharing}`, `deltasharing.rs`), by server URL: in memory only, never saved, journaled or
    /// returned.
    pub deltasharing_tokens: DeltaSharingTokens,
    /// How the Delta Sharing connector connects; `None` (the default):
    /// [`DeltaSharingSettings::from_env`] (`BICRAFT_DELTA_SHARING_CA_FILE`,
    /// `_TRUST_SERVER_CERTIFICATE`, `_ENCRYPT`).
    pub deltasharing_settings: Option<DeltaSharingSettings>,
    /// Organizational account tokens of FHIR servers for this session (`source.credentials {kind:
    /// fhir}`, `fhir.rs`), by base URL: in memory only, never saved, journaled or returned; a
    /// server without one is read anonymously.
    pub fhir_tokens: FhirTokens,
    /// How the FHIR connector connects; `None` (the default): [`FhirSettings::from_env`]
    /// (`BICRAFT_FHIR_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`, `_ENCRYPT`).
    pub fhir_settings: Option<FhirSettings>,
    /// Credentials of OpenSearch clusters for this session (`source.credentials {kind:
    /// opensearch}`, `opensearch.rs`), by host: in memory only, never saved, journaled or returned.
    pub opensearch_credentials: OpenSearchCredentials,
    /// How the OpenSearch connector connects; `None` (the default): [`OpenSearchSettings::from_env`]
    /// (`BICRAFT_OPENSEARCH_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`).
    pub opensearch_settings: Option<OpenSearchSettings>,
    /// Credentials of Elasticsearch clusters for this session (`source.credentials {kind:
    /// elasticsearch}`, `opensearch.rs`), by host: in memory only, never saved, journaled or
    /// returned.
    pub elasticsearch_credentials: OpenSearchCredentials,
    /// How the Elasticsearch connector connects; `None` (the default):
    /// `OpenSearchSettings::elasticsearch_from_env` (`BICRAFT_ELASTICSEARCH_CA_FILE`,
    /// `_TRUST_SERVER_CERTIFICATE`).
    pub elasticsearch_settings: Option<OpenSearchSettings>,
    /// Credentials of Exasol sources for this session (`source.credentials {kind: exasol}`,
    /// `exasol.rs`): in memory only, never saved, journaled or returned.
    pub exasol_credentials: ExasolCredentials,
    /// How the Exasol connector connects; `None` (the default): [`ExasolSettings::from_env`]
    /// (`BICRAFT_EXASOL_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`).
    pub exasol_settings: Option<ExasolSettings>,
    /// Credentials of IBM Netezza sources for this session (`source.credentials {kind:
    /// netezza}`, `netezza.rs`): in memory only, never saved, journaled or returned. The
    /// connector takes `pg_settings`.
    pub netezza_credentials: NetezzaCredentials,
    /// Credentials of Oracle sources for this session (`source.credentials {kind: oracle}`,
    /// `oracle.rs`): in memory only, never saved, journaled or returned.
    pub oracle_credentials: OracleCredentials,
    /// How the Oracle connector connects; `None` (the default): [`OracleSettings::from_env`]
    /// (`BICRAFT_ORACLE_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`).
    pub oracle_settings: Option<OracleSettings>,
    /// Credentials of Starburst sources for this session (`source.credentials {kind:
    /// starburst}`, `starburst.rs`), by host: in memory only, never saved, journaled or
    /// returned.
    pub starburst_credentials: StarburstCredentials,
    /// How the Starburst connector connects; `None` (the default):
    /// [`StarburstSettings::from_env`] (`BICRAFT_STARBURST_CA_FILE`, `_TRUST_SERVER_CERTIFICATE`,
    /// `_ENCRYPT`).
    pub starburst_settings: Option<StarburstSettings>,
    /// Credentials of Spark, Impala and Hive LLAP sources for this session (`source.credentials
    /// {kind: spark | impala | hivellap | azurehivellap}`, `hive.rs`): in memory only, never saved,
    /// journaled or returned.
    pub hive_credentials: HiveCredentials,
    /// How the Spark, Impala and Hive LLAP connectors connect; `None` (the default):
    /// [`HiveSettings::from_env`] (`BICRAFT_SPARK_*`, `BICRAFT_IMPALA_*`, `BICRAFT_HIVELLAP_*` or
    /// `BICRAFT_AZUREHIVELLAP_*`: `_CA_FILE`,
    /// `_TRUST_SERVER_CERTIFICATE`, `_ENCRYPT`).
    pub hive_settings: Option<HiveSettings>,
    /// The authorities `source.credentials {ca_file}` named for them, trusted beside those of their variables (each of
    /// the connectors has its own, so that they are added when it connects).
    pub(crate) hive_authorities: Vec<Vec<u8>>,
    /// Which DirectQuery tables' sources the session queries live (`view.set_direct_query`,
    /// `direct_query.rs`): in memory only, never saved or journaled.
    pub(crate) direct_query: direct_query::Settings,
    /// The revisions between which only live values were read again ([`Session::same_edits`]): from, to.
    pub(crate) renewed: Option<(u64, u64)>,
    /// The measures that pages watch to know when to ask their sources again (`live_refresh.rs`).
    pub(crate) watched: live_refresh::Watched,
    /// Tests: a fake Databricks warehouse the connector talks to instead of the real host.
    #[cfg(any(test, feature = "fake-endpoints"))]
    pub(crate) test_endpoint: Option<refresh::TestEndpoint>,
    /// Tests: a fake Snowflake account (host, loopback base, settings).
    #[cfg(any(test, feature = "fake-endpoints"))]
    pub(crate) snowflake_test_endpoint: Option<(String, String, bicraft_snowflake::Settings)>,
    /// The files `file.open` opened in this session, oldest first (cross-report drillthrough
    /// looks for target pages in them, `interact_cross.rs`).
    pub(crate) opened: Vec<PathBuf>,
    /// The cross-report target pages of the other reports read (`interact_cross.rs`).
    cross: interact::cross::Cache,
    /// Data-preview cache for [`Session::snapshot`] (decoded columns, evaluated visuals).
    preview: preview::PreviewCache,
    /// The Performance analyzer's recording (`perf.rs`): diagnostics, never saved.
    perf: perf::Recorder,
    /// Query diagnostics over the session (`query_diagnostics.rs`): never saved.
    query_diagnostics: query_diagnostics::Diagnostics,
    /// Resolved report images for [`Session::snapshot`] / [`Session::snapshot_assets`].
    images: images::ImageCache,
    /// Undo/redo steps and the atomic batch in progress (`history.rs`).
    history: history::History,
    /// The auto-recovery journal (`recovery.rs`); off unless [`Session::set_recovery`] turned it
    /// on.
    recovery: recovery::Recovery,
    /// The open file as the session read or wrote it last (`disk.rs`).
    disk: Option<disk::Seen>,
    /// Refresh state of the open file's backup, per revision (`refresh_info.rs`).
    refresh: refresh_info::Cache,
    /// What the last refresh of a PBIX read, so the next one keeps the tables whose sources did
    /// not change (`refresh_cache.rs`), also kept for the next session (`refresh_kept.rs`); a project keeps it in
    /// its data snapshot instead.
    refresh_reuse: Option<refresh_cache::PbixReuse>,
    /// Server mode (`sandbox.rs`, `docs/dev/server-mode.md`): the workspace root every path parameter is
    /// resolved under, and the command policy. `None` (the default): local mode, as before. Set
    /// only by [`Session::server`] / [`Session::from_env`], never changed afterwards.
    server: Option<sandbox::ServerConfig>,
    /// Raised from another thread to stop the running evaluation ([`Session::set_cancel`]).
    cancel: Option<Arc<AtomicBool>>,
    /// Told what a save or a refresh does ([`Session::set_writing`]).
    pub(crate) writing: Option<Teller>,
    /// Told which table is loading ([`Session::set_loading`]).
    loading: Option<Loading>,
    /// The query steps' tables the previews keep for the next ones (`query_preview.rs`, G221).
    pub(crate) kept_steps: query_preview::KeptSteps,
    /// Where what is kept between sessions is, instead of this user's own folders (`kept_here.rs`).
    pub(crate) kept_folder: Option<PathBuf>,
    /// The tables this session's queries load, kept for the next sessions (`preview_kept.rs`, G270).
    pub(crate) kept_tables: preview::kept::KeptTables,
    /// What the report last showed, for its next opening in a window (`preview_last.rs`).
    pub(crate) last_state: preview::last::LastState,
    /// The rows imports read, for the first question about each table (`read_rows.rs`, G806).
    pub(crate) read_rows: read_rows::ReadRows,
    /// The user names `source.credentials` gave the session's sources, in memory only, and what was
    /// last said of the rows the open project keeps (`kept_data.rs`, G270).
    pub(crate) source_users: kept_data::SourceUsers,
    pub(crate) data_state: kept_data::Cache,
    /// Which rows are the newest of each table of the open project (`newest_rows.rs`, G706).
    pub(crate) newest: newest_rows::Cache,
    /// The DAX query view's tabs of the open file (`dax_queries.rs`).
    pub(crate) dax_queries: dax_queries::State,
    /// The TMDL view's script tabs of the open file (`dax_queries.rs`).
    pub(crate) tmdl_scripts: dax_queries::State,
    /// The macros being recorded (`macro_record.rs`).
    pub(crate) recordings: macro_record::Recordings,
    /// What of the report's edits the older layout of its file cannot hold (`convert.rs`).
    pub(crate) legacy: convert::LegacyLeft,
    /// What `dax.cancel` moves on to stop the running `dax.evaluate` runs (`dax_queries.rs`).
    dax_cancel: dax_queries::Cancel,
    /// The order of [`Session::last_command`] among the session's runs (shared runs included).
    last_seq: u64,
    /// The last shared run ([`Session::execute_shared`]) and its order.
    last_shared: std::sync::Mutex<Option<(u64, LastCommand)>>,
    /// This session among the process's sessions ([`Session::snapshot_stamp`]).
    instance: snapshot::Instance,
    /// The validations the last snapshot computed, for the state they were computed on
    /// (`snapshot.rs`).
    snapshot_validation: snapshot::ValidationCache,
}

/// What [`Session::execute`] ran last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LastCommand {
    pub id: String,
    pub ok: bool,
    pub error: Option<String>,
    /// Unix time in milliseconds when the command finished.
    pub at_ms: u64,
    /// It was asked to say what it would do, not to do it ([`is_dry`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dry: bool,
    /// It kept a formula that has a mistake ([`kept_mistake`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mistake: bool,
}

/// Whether the answer `out` of a command that changed something says that a formula it wrote is not valid: kept as
/// written because the caller asked for it (`force`).
fn kept_mistake(out: &Value) -> bool {
    let invalid = |v: &Value| v.get("valid") == Some(&Value::Bool(false));
    invalid(out)
        || out
            .get("diagnostics")
            .and_then(Value::as_array)
            .is_some_and(|d| d.iter().any(invalid))
}

/// Whether `params` ask a command for a preview or a check of itself.
fn is_dry(params: &Value) -> bool {
    ["dry_run", "preview", "check"]
        .iter()
        .any(|k| params.get(k) == Some(&Value::Bool(true)))
}

/// Commands that never change the session: they do not bump [`Session::revision`].
pub const READ_ONLY_COMMANDS: &[&str] = &[
    "session.revision",
    "file.inspect",
    "dax.format",
    "dax.define_query",
    "daxq.quick_query",
    "daxq.column_statistics",
    "function.references",
    "dax.cancel",
    "dax.queries",
    "file.convert",
    "file.redact",
    "file.diff",
    "file.textconv",
    "rdl.outline",
    "file.merge",
    "file.open_in_desktop",
    "model.summary",
    "model.validate",
    "model.analyze",
    "model.usage",
    "model.lineage",
    "icon.search",
    "template.list",
    "model.document",
    "model.unused",
    "model.get",
    "table.get",
    "column.get",
    "column.values",
    "column.value_styles",
    "table.rows",
    "query.preview",
    "query.profile",
    "query.step_diff",
    "query.check",
    "query.expand_columns",
    "query.detect_types",
    "query.dependencies",
    "query.list",
    "query.steps",
    "query.apply_step",
    "query.edit_step",
    "query.remove_step",
    "query.move_step",
    "query.new",
    "query.extract_previous",
    "query.convert_parameter",
    "query.create_function",
    "query.functions",
    "query.column_from_examples",
    "query.combine_files",
    "query.rename",
    "query.folding",
    "query.native",
    "query.diagnose",
    "source.navigate",
    "source.settings",
    "table.entered_data",
    "shape_map.properties",
    "visual.records",
    "visual.rows",
    "visual.analyze",
    "visual.explain_anomaly",
    "measure.get",
    "relationship.list",
    "translation.list",
    "translations.export",
    "model.storage_stats",
    "model.data_state",
    "model.export_vpax",
    "dax.validate",
    "dax.validate_query",
    "role.check_filter",
    "dax.functions",
    "m.validate",
    "m.complete",
    "m.signature",
    "m.hover",
    "dax.evaluate",
    "tmdl.script",
    "tmdl.format",
    "tmdl.check",
    "tmdl.scripts",
    "report.summary",
    "report.validate",
    "report.contrast",
    "report.check",
    "report.extract",
    "report.render",
    // exports write a file, never the session's model or report
    "report.export_pdf",
    "report.print",
    "visual.export_data",
    "query.export",
    "query.export_template",
    "source.export_pbids",
    "visual.props",
    "visual.options",
    "visual.copy",
    "theme.get",
    "theme.export",
    "identity.list",
    "identity.export",
    "visual.propose_icons",
    // custom visual projects: files in a project folder, never the session
    "visual.scaffold",
    "visual.build",
    "visual.pack",
    // BIcraft's visuals written as .pbiviz files, never the session
    "visual.export_bicraft_visual",
    // a starting spec for the BIcraft Spec visual
    "visual.spec_template",
    "edit.history",
    // the viewer's interaction state (slicer selections, cross-filtering, page) is not the
    // model, the report or the source: no revision bump, no undo step
    "view.interact",
    "view.interactions",
    // read-only listings of the report
    "report_measure.list",
    "report.custom_visuals",
    "slicer.sync_list",
    "bookmark.list",
    // CI gates: reads the open file, or opens `path` in a private session
    "project.test",
    "about.licenses",
    "about.diagnostics",
    // data sources and environment profiles: listings and checks
    "sources.list",
    "env.list",
    "env.check",
    "parameter.list",
    // auto-recovery: the listing of recoverable journals
    "recovery.list",
    // the Performance analyzer's recording is diagnostics, not the model, the report or the
    // source: no revision bump, no undo step (`perf.rs`)
    "query.start_diagnostics",
    "query.stop_diagnostics",
    "query.diagnostics",
    "perf.start",
    "perf.stop",
    "perf.clear",
    "perf.refresh",
    "perf.measures",
    "perf.render",
    "perf.results",
    "perf.export",
    // Refresh visuals asks the next view to evaluate once: the report is not changed
    "report.refresh_visuals",
    // a visual's Refresh, likewise
    "visual.refresh",
    // this user's settings and caches: nothing of the open file
    "view.kept",
    // this user's macros (their files, the recording): only `macro.run` edits the open file
    "macro.record",
    "macro.stop",
    "macro.list",
    "macro.get",
    "macro.check",
    "macro.save",
    "macro.edit",
    "macro.remove",
];

/// Whether `id` may change the session (every command but [`READ_ONLY_COMMANDS`]).
pub fn is_mutating(id: &str) -> bool {
    commands_by_id().get(id).is_none_or(|(_, mutating)| *mutating)
}

/// Each command by its id, and whether it may change the session: a run asks several times, and
/// the tables hold hundreds of names.
fn commands_by_id() -> &'static HashMap<&'static str, (&'static Command, bool)> {
    static BY_ID: OnceLock<HashMap<&'static str, (&'static Command, bool)>> = OnceLock::new();
    BY_ID.once(|| {
        let mutating = |c: &Command| !READ_ONLY_COMMANDS.contains(&c.id);
        COMMANDS.iter().map(|c| (c.id, (c, mutating(c)))).collect()
    })
}

/// A process-wide order of command runs ([`Session::last_command_now`]).
fn next_seq() -> u64 {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// A user-visible operation. Ids are dotted (`file.open`, `dax.validate`).
pub struct Command {
    pub id: &'static str,
    pub label: &'static str,
    /// Human-readable parameter documentation, shown by `describe` and `list_commands`.
    pub params: &'static str,
    pub run: fn(&mut Session, &Value) -> Result<Value, String>,
    /// What the command may do in server mode, and which parameters are filesystem paths
    /// (`sandbox.rs`). Every command states it, so a new one has to decide.
    pub server: ServerPolicy,
    /// Where its button lives in the app: a ribbon tab and group, a context menu, or the palette
    /// only, with a short label and an icon (`command_ui.rs`, `docs/agents/commands-ui.md`).
    pub place: Place,
    /// Its key chord (`Ctrl+S`), unique across the table; `None` for most.
    pub shortcut: Option<&'static str>,
    /// What the session needs before the button is enabled ([`Session::command_enabled`]).
    pub enabled: &'static [Need],
    /// The parameters as a form schema (names, kinds, required), for the palette's form.
    pub form: &'static [Param],
    /// How the auto-recovery journal records it (`recovery.rs`): replayed from its parameters,
    /// a full copy after it (outside inputs), not at all, or a new journal base.
    pub replay: Replay,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommandInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub params: &'static str,
    /// Where the command's button lives (`command_ui.rs`).
    pub place: Place,
    pub shortcut: Option<&'static str>,
    /// The parameters as a form schema.
    pub form: &'static [Param],
    /// What the session needs before the button is enabled ([`Need::name`]).
    pub needs: Vec<&'static str>,
    /// What to know before running it: Undo does not take it back, and why (`history.rs`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_undone: Option<&'static str>,
    /// Whether the command can run now, when listed for a session
    /// ([`Session::available_commands`], [`Session::reader_commands`]); absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Why not, when `enabled` is false.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
}

impl Command {
    pub fn info(&self) -> CommandInfo {
        CommandInfo {
            id: self.id,
            label: self.label,
            params: self.params,
            place: self.place,
            shortcut: self.shortcut,
            form: self.form,
            needs: self.enabled.iter().map(|n| n.name()).collect(),
            not_undone: history::not_undone(self.id),
            enabled: None,
            disabled_reason: None,
        }
    }

    /// [`Command::info`] with `enabled` / `disabled_reason` for `caller` on session `s`.
    pub fn info_for(&self, s: &Session, caller: Caller) -> CommandInfo {
        let state = s.command_enabled(self.id, caller);
        CommandInfo {
            enabled: Some(state.is_ok()),
            disabled_reason: state.err(),
            ..self.info()
        }
    }
}

pub fn find_command(id: &str) -> Option<&'static Command> {
    commands_by_id().get(id).map(|(c, _)| *c)
}

/// The error of an id no command has, with the closest ones.
pub fn unknown_command(id: &str) -> String {
    repair_hints::unknown(id).0
}

pub fn list_commands(filter: Option<&str>) -> Vec<CommandInfo> {
    let named: Vec<CommandInfo> = COMMANDS
        .iter()
        .filter(|c| filter.is_none_or(|f| f.trim().is_empty() || command_listing::matches(c.id, c.label, f)))
        .map(Command::info)
        .collect();
    match filter {
        // no id or label holds the words: the commands whose parameters say them
        Some(f) if named.is_empty() => COMMANDS
            .iter()
            .filter(|c| command_listing::describes(c.id, c.label, c.params, f))
            .map(Command::info)
            .collect(),
        _ => named,
    }
}

/// Who is told the name of a table whose rows start loading ([`Session::set_loading`]).
struct Loading(Box<dyn Fn(&str) + Send + Sync>);

impl std::fmt::Debug for Loading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Loading")
    }
}

/// What a save, a refresh or an export of pages does now, table after table ([`Session::set_writing`]). Several
/// tables may be loaded at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writing<'a> {
    /// The rows of this table are loaded, or taken where they are.
    Loading(&'a str),
    /// So many rows were read for this table so far: told again as they are.
    Read(&'a str, u64),
    /// This table's rows, so many of them, are written in the form the file has them in.
    Table(&'a str, usize),
    /// Every table is: the file is put together.
    File,
    /// So many pages are drawn, of so many.
    Drawing(usize, usize),
}

impl std::fmt::Display for Writing<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Writing::Loading(table) => write!(f, "loading `{table}`"),
            Writing::Read(table, rows) => write!(f, "loading `{table}`, rows read: {rows}"),
            Writing::Table(table, rows) => write!(f, "writing `{table}`, rows: {rows}"),
            Writing::File => f.write_str("putting the file together"),
            Writing::Drawing(done, of) => write!(f, "drawing the pages, {done} of {of}"),
        }
    }
}

/// Who is told what a long command does ([`Session::set_writing`]).
#[derive(Clone)]
pub(crate) struct Teller(Arc<dyn Fn(Writing<'_>) + Send + Sync>);

impl Teller {
    pub(crate) fn tell(&self, now: Writing<'_>) {
        (self.0)(now);
    }

    /// Tells the rows read for `table` ([`Writing::Read`]).
    pub(crate) fn rows_of(&self, table: &str) -> bicraft_data::RowsRead {
        let (told, table) = (self.clone(), table.to_string());
        bicraft_data::RowsRead::new(move |rows| told.tell(Writing::Read(&table, rows)))
    }
}

impl std::fmt::Debug for Teller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Teller")
    }
}

/// The error text of a DAX evaluation stopped by [`Session::set_cancel`]'s flag.
pub const CANCELLED: &str = bicraft_env::deadline::CANCELLED;

impl Session {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets (or clears) the flag another thread raises to stop the running command, which then fails with
    /// [`CANCELLED`] in its text and leaves the files and the session as they were. Every command looks at
    /// it where it looks at the time a server gives it (`bicraft_env::deadline`); one whose file is in its place, or
    /// that ends before it looks again, is done and says so. The MCP HTTP transport raises it when
    /// the client closes the request's response stream.
    /// The MCP stdio transport raises it for `notifications/cancelled`. A batch also stops between two of
    /// its steps. Gives the flag there was.
    pub fn set_cancel(&mut self, flag: Option<Arc<AtomicBool>>) -> Option<Arc<AtomicBool>> {
        std::mem::replace(&mut self.cancel, flag)
    }

    /// `told` gets a table's name just before a visual's query loads its rows from their source
    /// (its Power Query query runs, for a file that keeps no data), so that a front end says what
    /// the reader waits for. Called from the threads that evaluate the visuals.
    pub fn set_loading(&mut self, told: impl Fn(&str) + Send + Sync + 'static) {
        self.loading = Some(Loading(Box::new(told)));
    }

    /// `told` gets what a save, a refresh or an export of pages does, as it begins it, so that a front end says how far a
    /// long one is. Called from the threads that load the tables.
    pub fn set_writing(&mut self, told: impl Fn(Writing<'_>) + Send + Sync + 'static) {
        self.writing = Some(Teller(Arc::new(told)));
    }

    /// Tells what a long command does ([`Session::set_writing`]).
    pub(crate) fn tell_writing(&self, now: Writing<'_>) {
        if let Some(told) = &self.writing {
            told.tell(now);
        }
    }

    /// The rows of `table` are about to be loaded ([`Session::set_loading`]).
    pub(crate) fn tell_loading(&self, table: &str) {
        if let Some(Loading(told)) = &self.loading {
            told(table);
        }
    }

    /// [`Session::execute`] with `cancel` as this run's own cancel flag, beside the session's
    /// ([`Session::set_cancel`]): raising it stops this run only (a preview a newer one replaces).
    pub fn execute_with_cancel(
        &mut self,
        id: &str,
        params: &Value,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<Value, String> {
        let _cancel = call_scope::cancel(cancel);
        self.execute(id, params)
    }

    /// The flags that stop the running command: the session's and the call's own.
    pub(crate) fn cancel_flags(&self) -> Vec<Arc<AtomicBool>> {
        self.cancel
            .iter()
            .cloned()
            .chain(call_scope::cancel_flags())
            .collect()
    }

    /// Whether the cancel flag ([`Session::set_cancel`]) is raised, the call's own, or its time is over;
    /// never once the command is past what can be cancelled ([`bicraft_env::deadline::placed`]).
    pub fn is_cancelled(&self) -> bool {
        !bicraft_env::deadline::is_placed()
            && (self
                .cancel
                .as_ref()
                .is_some_and(|f| f.load(std::sync::atomic::Ordering::Relaxed))
                || call_scope::cancelled()
                || self.dax_cancelled())
    }

    /// The last command run on this session, shared runs ([`Session::execute_shared`])
    /// included: what the live viewer shows.
    pub fn last_command_now(&self) -> Option<LastCommand> {
        let shared = self
            .last_shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        match shared {
            Some((seq, c)) if seq > self.last_seq => Some(c),
            _ => self.last_command.clone(),
        }
    }

    fn record_shared(&self, c: LastCommand) {
        let seq = next_seq();
        *self
            .last_shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((seq, c));
    }

    /// Runs one command. A panic inside a command is caught and reported as an error. This is a
    /// safety net, not a licence to panic. Commands do all fallible work first and mutate the
    /// session last, so an error or panic leaves the session as it was without cloning it (a
    /// session can hold a multi-gigabyte package).
    ///
    /// Records the outcome in [`Session::last_command`] and bumps [`Session::revision`] when a
    /// command that may change the session succeeds.
    pub fn execute(&mut self, id: &str, params: &Value) -> Result<Value, String> {
        self.run_command(id, params, false, &mut |cmd, s, p| (cmd.run)(s, p))
    }

    /// [`Session::execute`] for a step of an atomic batch, which rolls back if it fails.
    pub(crate) fn execute_step(&mut self, id: &str, params: &Value) -> Result<Value, String> {
        self.run_command(id, params, true, &mut |cmd, s, p| (cmd.run)(s, p))
    }

    /// [`Session::execute`] for a caller that sends the result as compact JSON: its text, the bytes
    /// `serde_json` writes for the value. A query's rows are written without a value per row.
    pub fn execute_text(&mut self, id: &str, params: &Value) -> Result<String, String> {
        let (value, rows) = self.execute_apart(id, params, false)?;
        preview::text_of(&value, &rows)
    }

    /// [`Session::execute`] with the rows of a query (`dax.evaluate`) apart, as the text of each of its results
    /// ([`preview::text_of`]); `batched`: a step of an atomic batch.
    pub(crate) fn execute_apart(
        &mut self,
        id: &str,
        params: &Value,
        batched: bool,
    ) -> Result<(Value, Vec<Vec<u8>>), String> {
        let mut rows = Vec::new();
        let value = self.run_command(id, params, batched, &mut |cmd, s, p| {
            if cmd.id != "dax.evaluate" {
                return (cmd.run)(s, p);
            }
            let (value, text) = cache_abf::dax_evaluate_text(s, p)?.into_parts();
            rows = text;
            Ok(value)
        })?;
        Ok((value, rows))
    }

    /// [`Session::execute`], the command run by `run`; `batched`: a step of an atomic batch.
    fn run_command(
        &mut self,
        id: &str,
        params: &Value,
        batched: bool,
        run: &mut dyn FnMut(&Command, &mut Session, &Value) -> Result<Value, String>,
    ) -> Result<Value, String> {
        // (what it was written from: no command's own)
        let read = history::read_revision(params);
        let own = params.get(history::READ_REVISION).map(|_| {
            let mut own = params.clone();
            if let Some(o) = own.as_object_mut() {
                o.shift_remove(history::READ_REVISION);
            }
            own
        });
        let params = own.as_ref().unwrap_or(params);
        // `recovery.apply` replays commands through this function: each is its own history step
        // and journal line, so the apply itself is neither
        // and so does `template.new`, whose steps run as one batch (one undo step, one journal
        // batch), and `macro.run`
        let replaying = matches!(id, "recovery.apply" | "template.new" | "macro.run");
        // what another document is made of is no part of the macro being recorded
        let aside =
            matches!(id, "recovery.apply" | "template.new").then(|| std::mem::take(&mut self.recordings));
        // the relationship dialogs' review (`check: true`) changes nothing: no undo step, no
        // journal line, no new revision (the preview's caches stay)
        // and so does `m.format` without `apply` (it only returns the formatted text), and the
        // visual calculation window's live preview and the bulk DAX edits' and the translation import's preview (`preview: true`)
        let probe = (matches!(id, "relationship.add" | "relationship.set")
            && params.get("check") == Some(&Value::Bool(true)))
            || (id == "m.format" && params.get("apply") != Some(&Value::Bool(true)))
            || (matches!(
                id,
                "visual.calculation.add"
                    | "visual.calculation.set"
                    | "model.replace_dax"
                    | "measure.from_template"
                    | "translations.import"
            ) && params.get("preview") == Some(&Value::Bool(true)));
        let before = if replaying || probe {
            None
        } else {
            history::before(self, id, batched)
        };
        let mut journal = if replaying || probe {
            None
        } else {
            recovery::before(self, id, params)
        };
        let queries = mquery::before(self, id);
        let typed = if probe || is_dry(params) {
            None
        } else {
            inferred_types::before(self, id)
        };
        let recorded = if probe || is_dry(params) {
            None
        } else {
            macro_record::before(self, id)
        };
        // (what is shown from another reading of the sources follows, as after a refresh)
        self.renew_due(direct_query::due(self, None));
        let kept = history::keeps_others(self, id);
        let written = read
            .filter(|_| before.is_some())
            .and_then(|_| history::written_from(self));
        let within = self.within_limits([id]);
        let _scripts = call_scope::scripts_kept();
        let _question = call_scope::question();
        // (what opens or refreshes loads the tables itself, and needs the memory; a save takes the rows as they
        // were read)
        let forgets = ["file.", "project."].iter().any(|p| id.starts_with(p))
            || matches!(id, "model.new" | "model.refresh");
        let takes = matches!(id, "file.save" | "file.save_as") && self.read_rows.has_some();
        if takes {
            let pool = self.preview.memory_pool();
            self.read_rows.spare(self.model.as_ref(), pool);
        } else if forgets {
            self.read_rows.clear();
        }
        let mut result = match find_command(id) {
            // a step of a batch whose time is over
            Some(_) if let Some(why) = server_limits::out_of_time(id) => Err(why),
            Some(_) if let Err(why) = kept => Err(why),
            None => Err(repair_hints::unknown_command(id)),
            Some(cmd) => match sandbox::prepare(self.server.as_ref(), cmd, params) {
                Err(e) => Err(e),
                Ok(params) => {
                    match catch_unwind(AssertUnwindSafe(|| preview::ample(|| run(cmd, self, &params)))) {
                        Ok(result) => result,
                        Err(_) => Err(refusal::fault(id, "")),
                    }
                }
            },
        };
        if takes {
            self.read_rows.clear();
        }
        disk::tell_finished(&mut result);
        result = server_limits::in_time(id, params, result).map_err(|e| refusal::said(id, e));
        result = untold_sizes::answer(result);
        // what follows a command that is done is done too
        let unhurried = server_limits::unhurried();
        // a visual that gets a column with value styles takes them, a renamed column's generated
        // measures follow it, a theme change reaches them (G152), in the command's undo step; a
        // failure there never fails the command
        if !probe
            && let Ok(Value::Object(out)) = &mut result
            && let Ok(Some(styles)) = catch_unwind(AssertUnwindSafe(|| {
                value_styles_apply::after_command(self, id, params, out)
            }))
        {
            out.insert("value_styles".into(), styles);
        }
        // and so do the icons in a theme colour (G147)
        if !probe
            && let Ok(Value::Object(out)) = &mut result
            && let Ok(Some(n)) = catch_unwind(AssertUnwindSafe(|| icons::after_theme(self, id)))
        {
            out.insert("icons_recoloured".into(), n);
        }
        if result.is_ok() {
            mquery::after(self, queries);
            inferred_types::after(self, typed);
            // (nothing is read from a source until a connector is allowed)
            if !self.direct_query.allow.is_empty() && direct_query::changes_sources(id, params) {
                direct_query::read_again(self);
            }
        }
        // a visual bound to a field parameter follows the model (part of the command's undo
        // step); opening, saving and undoing leave the report as it is
        if result.is_ok()
            && !probe
            && is_mutating(id)
            && !["file.", "project.", "edit.", "recovery."]
                .iter()
                .any(|p| id.starts_with(p))
        {
            if field_param_queries::sync(self.model.as_ref(), self.report.as_mut()) {
                self.report_dirty = true;
            }
            // and the visuals that find a value by its name have the model's language (G420)
            if (self.report_dirty || matches!(id, "model.set" | "model.set_properties"))
                && own_language::write(self)
            {
                self.report_dirty = true;
            }
            if let Some(r) = self.report.as_mut().filter(|_| self.report_dirty) {
                if report::may_change_fields(id) {
                    report::store_queries(r);
                } else {
                    debug_assert!(report::queries_stored(r), "{id} changed the fields of a visual");
                }
            }
        }
        // a report read from a legacy layout (opened, or read back after a save) has its field
        // parameter bindings as plain fields: read them as bound to the parameter again (no edit)
        if result.is_ok()
            && !probe
            && ["file.", "project."].iter().any(|p| id.starts_with(p))
            && convert::source_is_legacy(self)
        {
            field_param_queries::adopt_legacy(self.model.as_ref(), self.report.as_mut());
        }
        if let Ok(answer) = &result
            && !probe
        {
            fetched::follow(self, id, answer);
        }
        // what somebody else did since the caller read what it wrote back stays
        if result.is_ok()
            && let (Some(read), Some(written)) = (read, &written)
        {
            match history::settle(self, read, written) {
                Ok(true) => recovery::merged(&mut journal),
                Ok(false) => {}
                Err(why) => result = Err(why),
            }
        }
        history::after(self, id, before, result.is_ok());
        let failed = match &result {
            Err(e) if id == "model.refresh" => preview::no_values::of_refresh(e).or(self.refresh_failed),
            Ok(_) if forgets && !id.starts_with("file.save") && !is_dry(params) => None,
            _ => self.refresh_failed,
        };
        if failed != std::mem::replace(&mut self.refresh_failed, failed) && result.is_err() {
            // (the visuals without data say it)
            self.revision = self.revision.saturating_add(1);
            self.preview.revised();
        }
        // (a dry run changes nothing: what another caller read still holds)
        let dry_run = params.get("dry_run") == Some(&Value::Bool(true));
        if result.is_ok() && is_mutating(id) && !probe && !dry_run {
            self.revision = self.revision.saturating_add(1);
            self.preview.revised();
            if id == "dax.clear_cache" {
                self.preview.same_as_before(self);
            }
            // its own refresh is no change of another program
            disk::note_rows(self);
        }
        recovery::after(self, id, params, journal, result.is_ok());
        if let Ok(Value::Object(out)) = &mut result
            && !probe
            && let Some(said) = convert::left_by_the_layout(self, id)
        {
            out.insert("legacy_layout".into(), said);
        }
        if result.is_ok() {
            macro_record::after(self, id, params, recorded);
        }
        if let Some(recordings) = aside {
            self.recordings = recordings;
        }
        server_limits::tell_storage(&mut result);
        drop(unhurried);
        drop(within);
        self.last_seq = next_seq();
        self.last_command = Some(LastCommand {
            id: id.to_string(),
            ok: result.is_ok(),
            error: result.as_ref().err().cloned(),
            at_ms: now_ms(),
            dry: probe || is_dry(params),
            mistake: !READ_ONLY_COMMANDS.contains(&id) && result.as_ref().is_ok_and(kept_mistake),
        });
        result
    }

    /// Runs commands in order and stops at the first error, returning the results so far. The
    /// steps before the error stay applied (each is its own undo step); see
    /// [`Session::batch_atomic`] for all-or-nothing.
    pub fn batch(&mut self, steps: &[(String, Value)]) -> Result<Vec<Value>, (usize, String, Vec<Value>)> {
        let _within = self.within_limits(steps.iter().map(|(id, _)| id.as_str()));
        let mut out = Vec::with_capacity(steps.len());
        for (i, (id, params)) in steps.iter().enumerate() {
            match self.execute(id, params) {
                Ok(v) => out.push(v),
                Err(e) => return Err((i, e, out)),
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod dax_quick_tests;
#[cfg(test)]
mod filter_edit_tests;
#[cfg(test)]
mod filter_relative_tests;
#[cfg(test)]
mod lineage_tests;
#[cfg(test)]
mod m92_tests;
#[cfg(test)]
mod m_error_context_tests;
#[cfg(test)]
mod whole_reads_tests;
#[cfg(test)]
use preview::fuzz::smoke::pace;
#[cfg(test)]
#[path = "../../../testsupport/both_engines.rs"]
mod both_engines;
#[cfg(test)]
mod pages_both_ways_tests;
#[cfg(test)]
mod query_check_tests;
#[cfg(test)]
mod query_combine_tests;
#[cfg(test)]
mod query_deps_tests;
#[cfg(test)]
mod query_function_tests;
#[cfg(test)]
mod query_profile_tests;
#[cfg(test)]
mod query_step_diff_tests;
#[cfg(test)]
mod query_steps_tests;
#[cfg(test)]
mod query_transforms_tests;
#[cfg(test)]
mod report_apply_tests;
#[cfg(test)]
mod report_tests;
#[cfg(test)]
mod save_tests;
#[cfg(test)]
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;
mod twin_names;
#[cfg(test)]
mod usage_tests;
mod value_icons;
#[cfg(test)]
mod visual_conditional_tests;
#[cfg(test)]
mod visual_fields_tests;
#[cfg(test)]
mod visual_props_tests;
#[cfg(test)]
mod visual_rows_tests;
#[cfg(test)]
mod visual_series_tests;
mod zones;
