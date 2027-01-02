//! Home › Get data (G58; Power BI Desktop's Get data and Navigator): a dialog that first shows
//! the sources BIcraft's Power Query evaluator reads (an Excel workbook, a text or CSV file, a
//! JSON file, an XML file, a Parquet file, an Access database, a SQLite database, a folder, a SQL Server, PostgreSQL, MySQL, MariaDB, IBM Db2, IBM Informix, SAP HANA or Vertica
//! database, a ClickHouse, Starburst, Spark or Impala server, an Exasol cluster, a Hive LLAP or Azure HDInsight Interactive Query database; Enter
//! data; a
//! blank query through `table.import`'s form), then, once a file is picked (or a server and
//! database typed) and Connect runs `source.navigate`, the Navigator: the source's items with a
//! check box each, a preview of the one clicked (`query.preview` on its query), and Load, which
//! runs `source.load` with the checked items (one undo step). Transform data opens the checked
//! items in the Power Query editor (`crate::pq_editor`) instead, as new queries.
//!
//! Web, OData feed, SharePoint folder, SharePoint list and Hadoop File (HDFS) take an http(s)
//! address and, optionally,
//! a credential (anonymous, basic, Web API key, bearer token) and the level (URL prefix) it
//! applies to: Connect first runs `source.credentials {kind: web, …}` when one is chosen (the
//! secrets are emptied once sent), then `source.navigate {kind: web | odata | sharepoint_folder |
//! sharepoint_list | hdfs, url}`; previews and Load pass the answer's `allow_connectors` (`web`,
//! `odata`, `sharepoint`, `hdfs`).
//!
//! A Snowflake account or a Databricks SQL warehouse (G58) takes a host, a warehouse (an HTTP path
//! for Databricks), an optional role and database (or catalog) and an access token: Connect first
//! runs `source.credentials {kind: snowflake | databricks, server, token}` when a token is typed
//! (the field is emptied once sent), then `source.navigate`. Google BigQuery (G21) takes an optional An Azure Data Explorer cluster (G21)
//! billing project and project and an access token: Connect runs `source.credentials {kind:
//! bigquery, token}` when a token is typed, then `source.navigate {kind: bigquery, project?,
//! billing_project?}`.
//! takes the same form without the warehouse: the cluster, an optional database and a token (else
//! the cluster's `source.sign_in`, else `BICRAFT_KUSTO_TOKEN`), then `source.navigate {kind:
//! kusto, server, database?}`. Google Sheets (G21) takes the spreadsheet's URL and an access
//! token: `source.credentials {kind: googlesheets, token}` when one is typed, then
//! `source.navigate {kind: googlesheets, url}`. Google Analytics (G21) takes an optional property id, the
//! API names of its dimensions and measures and an access token: `source.credentials {kind:
//! googleanalytics, token}` when one is typed, then `source.navigate {kind: googleanalytics,
//! property?, dimensions?, measures?}`.
//!
//! A SQL Server database (lot 11), a PostgreSQL, MySQL, IBM Db2 or IBM Informix database (G21) takes a server, a database, an
//! optional SQL statement and a login; an SAP HANA database (G21) the same without the database; Spark and
//! Impala (G21) a server and a login (Spark also its protocol, Impala anonymous access instead of a
//! login) without a database or a statement; Hive LLAP and Azure HDInsight Interactive Query (G21) a
//! server, a database and a login (Hive LLAP also its Thrift transport), without a statement;
//! MariaDB (G21) a server, an optional database (none:
//! every database) and a login, without a statement. Azure's databases have entries of their own (G21): Azure SQL
//! database, Azure Synapse Analytics SQL and Azure SQL Managed Instance run `source.navigate {kind:
//! sqlserver}` (Desktop writes `Sql.Database` for them), Azure Database for PostgreSQL and for
//! MySQL `{kind: azure_postgresql | azure_mysql}` (their Azure functions), with no SQL statement;
//! Amazon Redshift `{kind: amazon_redshift}` (`AmazonRedshift.Database`, the PostgreSQL
//! connector) and Azure HorizonDB `{kind: azure_horizondb}` (`AzureHorizonDB.Database`, the
//! PostgreSQL connector), with none either; Vertica (G21) `{kind: vertica}` a server, a database and a login,
//! without a statement (`Vertica.Database`, the PostgreSQL connector's client in its Vertica mode).
//! ClickHouse (G21) `{kind: clickhouse}` a server (`host[:port]`, 8443 by default), an optional
//! database (none: every database) and a login, without a statement (`ClickHouse.Database`).
//! Starburst (G21) `{kind: starburst}` a server (`host[:port]`, 443 by default), an optional
//! catalog (none: every catalog) and a login, without a statement (`StarburstPresto.Contents`).
//! Exasol (G21) `{kind: exasol}` a server, whether the connection is encrypted and a login,
//! without a database or a statement (`Exasol.Database`).
//! Azure Blob Storage (G21) takes an account's name or URL and an optional container, Azure Data
//! Lake Storage Gen2 a folder's URL, both a credential (an account key, an organizational
//! account's token, else its sign-in, a shared access signature, or anonymous access): Connect
//! runs `source.credentials {kind: azurestorage, account}` when a secret is typed (emptied once
//! sent) or anonymous
//! access is chosen, then `source.navigate {kind: azurestorage, account, container?}` (the
//! containers, or one container's files and its CSV files appended, as a folder's) or `{kind:
//! azurestorage, url}`. Azure Table Storage (an account, an account key or an organizational
//! account) navigates `{kind: azurestorage, account, service: table}` (the account's tables);
//! Azure HDInsight (HDFS) (the cluster's storage account, an optional container, an account key
//! or anonymous access) `{kind: azurestorage, account, container?, service: hdinsight}`.
//! Dataverse (G21) takes the environment's domain alone and signs in with Microsoft Entra ID only
//! (the environment's sign-in, run from the entry, the command palette or Data source settings): Connect runs
//! `source.navigate {kind: dataverse, server}` (`CommonDataService.Database`, the SQL Server
//! connector over the environment's TDS endpoint), with no token field.
//! Azure Cosmos DB (G21) takes the account's URL, an optional database and the account key:
//! `source.credentials {kind: cosmosdb, url, key}` when a key is typed, then `source.navigate
//! {kind: cosmosdb, url, database?}` (`DocumentDB.Contents`). Azure Resource Graph (G21) takes a
//! query, an optional scope with its subscription or management group ids, whether every record
//! is read, and an access token: `source.credentials {kind: resourcegraph, token}` when one is
//! typed (else the sign-in), then `source.navigate {kind: resourcegraph, query, scope?,
//! subscriptions?, management_groups?, result_truncated?}` (`AzureResourceGraph.Query`).
//! Each database entry: Connect first runs `source.credentials` with the login
//! (held by the session in memory only; the password field is emptied once sent and never kept
//! in [`App::sent`]), then `source.navigate`; previews and Load pass the answer's
//! `allow_connectors`.
//!
//! The ribbon's Get data button, the palette's `source.navigate` and `source.load` without
//! their values open the dialog ([`intercept`]); programmatic calls never do.
//!
//! ODBC, Dynamics NAV, Python script and R script (G21, G58) sit together: ODBC takes a connection
//! string, an optional SQL statement and a Basic credential (Connect runs `source.credentials
//! {kind: odbc, connection_string, user}` when a user name is typed, kept as the mapped
//! connector's sign-in, then `source.navigate {kind: odbc, connection_string, query?}`); Dynamics
//! NAV takes the OData URL, a company and a Basic credential (`source.credentials {kind: web,
//! authentication: basic}` for the URL, then `{kind: dynamics_nav, url, company}`); a script entry
//! takes the script and the user's allowance to run it in their own interpreter, which Connect,
//! previews and Load pass as `allow_connectors: ["python" | "r"]` (`{kind: python | r, script}`):
//! without it nothing runs. PDF (G58) is a file entry (`{kind: pdf, path}`).
//!
//! Eight more entries sit together before ODBC (G21, G58): Oracle database (a server, an optional
//! SQL statement and a login, `{kind: oracle}`, no database) and IBM Netezza (a server, a database
//! and a login, `{kind: netezza}`) as database entries; Starburst (Microsoft Entra ID) (the
//! Starburst fields with an access token instead of the login: `source.credentials {kind:
//! starburst, authentication: token}`, then `{kind: starburst_entra}`); Azure Cosmos DB v2 (the
//! account's URL and key, `{kind: cosmosdb_v2, url}`); Dynamics 365 Business Central
//! (on-premises) (Dynamics NAV's fields, `{kind: business_central_onprem}`); Active Directory (a
//! domain and an alternate credential, `source.credentials {kind: activedirectory}` then `{kind:
//! activedirectory, domain}`); Amazon S3 (an optional bucket or folder URL and an access key,
//! `source.credentials {kind: amazons3}` then `{kind: amazons3, url?}`); OLE DB (a connection
//! string and an optional statement, `{kind: oledb}`, signed in as its mapped connector).
//!
//! Ten entries follow them (G21, G58; [`ServiceForm`]): SQL database in Fabric (a workspace id
//! and a SQL database id, `{kind: fabric_sql}`) and Fabric SQL analytics endpoint (a workspace
//! id, an item's name and type, `{kind: fabric_sql_analytics}`), signed in with Microsoft Entra ID
//! only, no credential typed; OneLake Files (a path and an optional access token, stored as the
//! Azure Storage account `onelake`'s, then `{kind: onelake, path}`); Amazon Athena (a DSN and an
//! optional access key, `source.credentials {kind: amazonathena, dsn}` then `{kind: amazonathena,
//! dsn}`); Delta Sharing (the server's URL, an optional share and a bearer token,
//! `source.credentials {kind: deltasharing, url, token}` then `{kind: deltasharing, url, share?}`);
//! OpenSearch Project and Amazon OpenSearch Service (a server, a port, SSL, then nothing stored, a
//! Basic credential or an AWS access key, `source.credentials {kind: opensearch, authentication}`
//! then `{kind: opensearch | amazon_opensearch, server, port?, use_ssl}`); Elasticsearch (the
//! cluster's URL, an optional key column name, then nothing stored or a Basic credential,
//! `source.credentials {kind: elasticsearch, url, authentication: basic}` then `{kind:
//! elasticsearch, url, key_column?}`); FHIR (the
//! server's base URL, an optional search query and an organizational account's access token,
//! `source.credentials {kind: fhir, url, token}` then `{kind: fhir, url, search_query?}`; the
//! Navigator names a previewed type's columns of nested values, to expand or remove before Load);
//! Intune Data Warehouse (v2) (the feed URL, the days of history and an organizational account's
//! access token, `source.credentials {kind: web, url, authentication: organizational, token}`
//! then `{kind: intune, url, max_history_days?}`); Google BigQuery (Microsoft Entra ID), next to
//! Google BigQuery (the billing project, the advanced options Learn lists: the audience URI, the
//! Storage API, the connection and command timeouts, and an Entra access token,
//! `source.credentials {kind: bigquery, server: GoogleBigQueryAad, token}` then `{kind:
//! bigquery_entra, billing_project, audience?, use_storage_api?, connection_timeout?,
//! command_timeout?}`).
//!
//! Four more follow (G21, G58): Azure Cost Management (Learn's scope choice, the scope value, the
//! number of months and the optional start and end dates, `{kind: costmanagement, scope,
//! scope_value, months, start_date?, end_date?}`, read with Azure Resource Graph's token);
//! Microsoft Outlook Calendar (Learn's two advanced options, `{kind: outlook_calendar,
//! hierarchical, column_view}`, Microsoft Graph's sign-in); AtScale cubes (the XMLA endpoint's URL,
//! then a user name and password or an API token, `source.credentials {kind: atscale, server,
//! authentication}` then `{kind: atscale, server}`); SQL Server Analysis Services database (the
//! URL of msmdpump.dll, an optional database, then a user name and password, a token or anonymous
//! access, `source.credentials {kind: analysisservices}` then `{kind: analysisservices, server,
//! database?}`). The cube entries' Navigator lists cubes and perspectives that load only once
//! Cube.Transform picks their columns, so their check boxes start off: a click on one lists its
//! dimensions, hierarchies, levels and measures under it (`source.navigate {…, view}`,
//! [`crate::cube_tree`]), and checking fields there gives the item the query of that view
//! (`source.navigate {…, view, fields}`), previews it and ticks it for Load. Smartsheet (G58) follows them:
//! the region (US or EU) and a pasted API access token (Desktop's OAuth sign-in is not available),
//! `source.credentials {kind: smartsheet, token}` when one is typed, then `{kind: smartsheet,
//! region}`. Azure Synapse Analytics workspace (G58) takes nothing but its two sign-ins
//! (`{kind: synapse_workspace}`), Data Virtuality LDW (G58) a server, a database and a login
//! (`source.credentials {kind: datavirtuality}`, then `{kind: datavirtuality, server, database}`,
//! no statement). SIS-CC SDMX (G58) takes a data query URL, Learn's three display formats and an
//! optional label language (`{kind: sdmx, url, option, language?}`): its call is the table, so
//! the answer is one item, checked and previewed at once, as Web's answer for a CSV URL is.
//! Cognite Data Fusion (OData) (a data source identifier and an optional CDF API URL, `{kind:
//! cognite, project, environment?}`) and Power BI datamarts (a TDS endpoint, `{kind: datamarts,
//! server}`, its databases as the Navigator's folders) sign in with Microsoft Entra ID only.
//!
//! A Navigator item that holds others ([`Item::open`]: a Synapse workspace, pool or database, a
//! Smartsheet workspace or folder) loads nothing itself: a click runs `source.navigate` with the
//! parameters its answer gave (`navigate`, or Smartsheet's `within`) and shows that level, Up one
//! level the one above ([`GetData::levels`]); the focus goes to the level's first item. A
//! Smartsheet sheet listed under the root's Sheets or Reports loads under its own name.
//!
//! The entries that take an organizational account's token (FHIR, BigQuery (Microsoft Entra
//! ID), Intune, OData feed, the two Fabric entries, Dataverse, Common Data Service (legacy),
//! Business Central, Azure Data Explorer, Azure Resource Graph, Azure Cost Management, the Azure
//! Blob, Data Lake and Table Storage entries, OneLake Files, Starburst (Microsoft Entra ID),
//! Analysis Services, Outlook Calendar, Azure Synapse Analytics workspace, Cognite Data Fusion
//! (OData), Power BI datamarts) share one section
//! ([`EntraSignIn`]): Sign in with
//! Microsoft Entra ID runs `source.sign_in` (`{kind: fhir, url}`, `{kind: bigquery, scope}`,
//! `{kind: web | odata, url}` (Cognite's the origin of the host serving the project), `{kind:
//! sqlserver, server}` (a datamart's endpoint too), `{kind: kusto, server}`, `{kind:
//! resourcegraph}` (Synapse's Azure Resource Manager too), `{kind: azurestorage, account}`, `{kind:
//! starburst, server, scope}`, `{kind: analysisservices, server}`, with the scope the engine gives
//! each but Starburst's), opens the
//! answer's page in the browser (or shows the device code) and follows the sign-in through
//! `source.settings` until it ends.
//!
//! Opening a `.pbids` file opens the dialog on its first connection ([`open_pbids`]): the Navigator
//! of a local file or folder, or the database or address filled in for Connect (G103).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

pub const NAVIGATE: &str = "source.navigate";
pub const LOAD: &str = "source.load";
pub const CREDENTIALS: &str = "source.credentials";
/// The commands the dialog runs (the coverage test reads it).
pub const COMMANDS: &[&str] = &[
    NAVIGATE,
    LOAD,
    CREDENTIALS,
    crate::source_settings::SIGN_IN,
    crate::source_settings::LIST,
    "query.preview",
    "table.import",
    "table.enter_data",
];
/// Rows a preview shows.
const PREVIEW_ROWS: usize = 50;
/// Most items listed.
const MAX_LISTED: usize = 1000;
/// While a sign-in is pending, `source.settings` is asked this often (seconds).
const SIGN_IN_POLL_SECS: f64 = 1.0;
/// The Fabric REST API, which lists a workspace's items, and the host every Fabric SQL endpoint
/// signs in under (`source.sign_in {kind: sqlserver, server}`).
const FABRIC_API_HOST: &str = "api.fabric.microsoft.com";
const FABRIC_SQL_HOST: &str = "fabric.microsoft.com";
/// The domain of every Azure Synapse Analytics SQL endpoint, whose one sign-in serves them all
/// (`source.sign_in {kind: sqlserver, server}`).
const SYNAPSE_SQL_DOMAIN: &str = "sql.azuresynapse.net";
/// Business Central online's API, for every environment (`source.sign_in {kind: web, url}`).
const BUSINESS_CENTRAL_API: &str = "https://api.businesscentral.dynamics.com/";
/// Microsoft Graph, which Outlook Calendar reads (`source.sign_in {kind: odata, url}`).
const MICROSOFT_GRAPH: &str = "https://graph.microsoft.com/";
/// OneLake's token is the one of this Azure Storage account (`source.sign_in {kind:
/// azurestorage, account}`).
const ONELAKE_ACCOUNT: &str = "onelake";
/// Cognite Data Fusion's CDF API URL when none is typed (the connector's default,
/// docs/formats/cognite.md), signed in to by its host.
const COGNITE_API: &str = "https://api.cognitedata.com";
/// Longest text drawn in a preview cell (characters).
const MAX_CELL: usize = 60;

/// A source of the gallery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Excel,
    Csv,
    Json,
    Xml,
    Parquet,
    Pdf,
    Html,
    Access,
    Sqlite,
    DuckDb,
    Zip,
    Folder,
    Sql,
    Postgres,
    MySql,
    MariaDb,
    SingleStore,
    Db2,
    Informix,
    Hana,
    Exasol,
    Spark,
    Impala,
    HiveLlap,
    AzureHiveLlap,
    AzureSql,
    AzureSynapse,
    AzureSqlMi,
    AzurePostgres,
    AzureMySql,
    AzureHorizonDb,
    Redshift,
    Vertica,
    ClickHouse,
    Starburst,
    Snowflake,
    Databricks,
    BigQuery,
    BigQueryEntra,
    GoogleSheets,
    GoogleAnalytics,
    Kusto,
    KqlDatabase,
    Dataverse,
    AzureBlob,
    AzureDataLake,
    AzureTable,
    AzureHdInsight,
    CosmosDb,
    ResourceGraph,
    DataverseLegacy,
    BusinessCentral,
    SalesforceObjects,
    SalesforceReports,
    Web,
    OData,
    SharePointFolder,
    SharePointList,
    Hdfs,
    Oracle,
    Netezza,
    StarburstEntra,
    CosmosDbV2,
    BusinessCentralOnPrem,
    ActiveDirectory,
    AmazonS3,
    OleDb,
    FabricSql,
    FabricSqlAnalytics,
    FabricWarehouse,
    FabricLakehouse,
    OneLake,
    AmazonAthena,
    DeltaSharing,
    OpenSearch,
    AmazonOpenSearch,
    Elasticsearch,
    Fhir,
    Intune,
    CostManagement,
    OutlookCalendar,
    AtScale,
    AnalysisServices,
    Smartsheet,
    SynapseWorkspace,
    DataVirtuality,
    Sdmx,
    Cognite,
    Datamarts,
    Odbc,
    DynamicsNav,
    PythonScript,
    RScript,
}

impl Source {
    pub const ALL: [Source; 93] = [
        Source::Excel,
        Source::Csv,
        Source::Json,
        Source::Xml,
        Source::Parquet,
        Source::Pdf,
        Source::Html,
        Source::Access,
        Source::Sqlite,
        Source::DuckDb,
        Source::Zip,
        Source::Folder,
        Source::Sql,
        Source::Postgres,
        Source::MySql,
        Source::MariaDb,
        Source::SingleStore,
        Source::Db2,
        Source::Informix,
        Source::Hana,
        Source::Exasol,
        Source::Spark,
        Source::Impala,
        Source::HiveLlap,
        Source::AzureHiveLlap,
        Source::AzureSql,
        Source::AzureSynapse,
        Source::AzureSqlMi,
        Source::AzurePostgres,
        Source::AzureMySql,
        Source::AzureHorizonDb,
        Source::Redshift,
        Source::Vertica,
        Source::ClickHouse,
        Source::Starburst,
        Source::Snowflake,
        Source::Databricks,
        Source::BigQuery,
        Source::BigQueryEntra,
        Source::GoogleSheets,
        Source::GoogleAnalytics,
        Source::Kusto,
        Source::KqlDatabase,
        Source::Dataverse,
        Source::AzureBlob,
        Source::AzureDataLake,
        Source::AzureTable,
        Source::AzureHdInsight,
        Source::CosmosDb,
        Source::ResourceGraph,
        Source::DataverseLegacy,
        Source::BusinessCentral,
        Source::SalesforceObjects,
        Source::SalesforceReports,
        Source::Web,
        Source::OData,
        Source::SharePointFolder,
        Source::SharePointList,
        Source::Hdfs,
        Source::Oracle,
        Source::Netezza,
        Source::StarburstEntra,
        Source::CosmosDbV2,
        Source::BusinessCentralOnPrem,
        Source::ActiveDirectory,
        Source::AmazonS3,
        Source::OleDb,
        Source::FabricSql,
        Source::FabricSqlAnalytics,
        Source::FabricWarehouse,
        Source::FabricLakehouse,
        Source::OneLake,
        Source::AmazonAthena,
        Source::DeltaSharing,
        Source::OpenSearch,
        Source::AmazonOpenSearch,
        Source::Elasticsearch,
        Source::Fhir,
        Source::Intune,
        Source::CostManagement,
        Source::OutlookCalendar,
        Source::AtScale,
        Source::AnalysisServices,
        Source::Smartsheet,
        Source::SynapseWorkspace,
        Source::DataVirtuality,
        Source::Sdmx,
        Source::Cognite,
        Source::Datamarts,
        Source::Odbc,
        Source::DynamicsNav,
        Source::PythonScript,
        Source::RScript,
    ];

    /// Whether the source is a database server (a server, a database, a login).
    fn is_database(self) -> bool {
        matches!(
            self,
            Source::Sql
                | Source::Postgres
                | Source::MySql
                | Source::MariaDb
                | Source::SingleStore
                | Source::Db2
                | Source::Informix
                | Source::Hana
                | Source::Exasol
                | Source::Spark
                | Source::Impala
                | Source::HiveLlap
                | Source::AzureHiveLlap
                | Source::AzureSql
                | Source::AzureSynapse
                | Source::AzureSqlMi
                | Source::AzurePostgres
                | Source::AzureMySql
                | Source::AzureHorizonDb
                | Source::Redshift
                | Source::Vertica
                | Source::DataVirtuality
                | Source::ClickHouse
                | Source::Starburst
                | Source::Oracle
                | Source::Netezza
                | Source::StarburstEntra
        )
    }

    /// Whether the source names a database besides the server (SAP HANA's, Exasol's, Spark's,
    /// Impala's and Oracle's functions take the server alone: its schemas or databases come first
    /// in the Navigator).
    fn takes_database(self) -> bool {
        !matches!(
            self,
            Source::Hana | Source::Exasol | Source::Spark | Source::Impala | Source::Oracle
        )
    }

    /// Whether the database may be left empty (MariaDB's and ClickHouse's Navigators then list
    /// every database, Starburst's every catalog).
    fn database_optional(self) -> bool {
        matches!(
            self,
            Source::MariaDb | Source::ClickHouse | Source::Starburst | Source::StarburstEntra
        )
    }

    /// Whether the catalog is the database field's name (Starburst's).
    fn is_starburst(self) -> bool {
        matches!(self, Source::Starburst | Source::StarburstEntra)
    }

    /// Whether the database runs a SQL statement typed in the gallery (the Azure PostgreSQL and
    /// MySQL, MariaDB, Amazon Redshift, Vertica, Data Virtuality, ClickHouse, Starburst, Exasol, Spark, Impala and
    /// Hive LLAP functions take none).
    fn takes_statement(self) -> bool {
        !matches!(
            self,
            Source::AzurePostgres
                | Source::AzureMySql
                | Source::AzureHorizonDb
                | Source::MariaDb
                | Source::SingleStore
                | Source::Redshift
                | Source::Vertica
                | Source::DataVirtuality
                | Source::ClickHouse
                | Source::Starburst
                | Source::Exasol
                | Source::Spark
                | Source::Impala
                | Source::HiveLlap
                | Source::AzureHiveLlap
                | Source::Netezza
                | Source::StarburstEntra
        )
    }

    /// The `kind` of `source.credentials` (the connector's).
    fn credential_kind(self) -> &'static str {
        match self {
            Source::AzureSql | Source::AzureSynapse | Source::AzureSqlMi => "sqlserver",
            Source::AzurePostgres | Source::AzureHorizonDb | Source::Redshift => "postgresql",
            Source::AzureMySql | Source::SingleStore => "mysql",
            Source::StarburstEntra => "starburst",
            other => other.kind(),
        }
    }

    /// Whether the source is a cloud service (a host and a warehouse but for Azure Data Explorer, or BigQuery's projects; a
    /// token).
    fn is_cloud(self) -> bool {
        matches!(
            self,
            Source::Snowflake
                | Source::Databricks
                | Source::BigQuery
                | Source::GoogleSheets
                | Source::GoogleAnalytics
                | Source::Kusto
                | Source::KqlDatabase
                | Source::Dataverse
                | Source::CosmosDb
                | Source::ResourceGraph
                | Source::DataverseLegacy
                | Source::BusinessCentral
                | Source::SalesforceObjects
                | Source::SalesforceReports
                | Source::CosmosDbV2
        )
    }

    /// Whether the source is a Salesforce org's objects or reports (a login URL, a token).
    fn is_salesforce(self) -> bool {
        matches!(self, Source::SalesforceObjects | Source::SalesforceReports)
    }

    /// Whether the source is a local text file or a folder of them.
    fn is_text_files(self) -> bool {
        matches!(self, Source::Csv | Source::Folder)
    }

    /// Whether the source is an Azure Storage account (an account or a Data Lake URL, a
    /// credential).
    fn is_storage(self) -> bool {
        matches!(
            self,
            Source::AzureBlob | Source::AzureDataLake | Source::AzureTable | Source::AzureHdInsight
        )
    }

    /// Whether the source is an ODBC or OLE DB connection, a Dynamics NAV or Business Central
    /// (on-premises) server instance, an Active Directory forest, Amazon S3 or a script (their own
    /// fields, [`OtherForm`]).
    fn is_other(self) -> bool {
        matches!(
            self,
            Source::Odbc
                | Source::DynamicsNav
                | Source::PythonScript
                | Source::RScript
                | Source::OleDb
                | Source::BusinessCentralOnPrem
                | Source::ActiveDirectory
                | Source::AmazonS3
        )
    }

    /// Whether the source is an item of Microsoft Fabric (a SQL database, a SQL analytics
    /// endpoint), a OneLake folder, an Amazon Athena DSN, a Delta Sharing server, an OpenSearch or
    /// Elasticsearch cluster, a FHIR server, Azure Cost Management, Outlook Calendar, an AtScale
    /// or Analysis Services endpoint, Smartsheet or Azure Synapse Analytics workspaces, an SDMX data
    /// query, a Cognite Data Fusion project or a Power BI datamart (their own fields, [`ServiceForm`]).
    fn is_service(self) -> bool {
        matches!(
            self,
            Source::FabricSql
                | Source::FabricSqlAnalytics
                | Source::FabricWarehouse
                | Source::FabricLakehouse
                | Source::OneLake
                | Source::AmazonAthena
                | Source::DeltaSharing
                | Source::OpenSearch
                | Source::AmazonOpenSearch
                | Source::Elasticsearch
                | Source::Fhir
                | Source::Intune
                | Source::BigQueryEntra
                | Source::CostManagement
                | Source::OutlookCalendar
                | Source::AtScale
                | Source::AnalysisServices
                | Source::Smartsheet
                | Source::SynapseWorkspace
                | Source::Sdmx
                | Source::Cognite
                | Source::Datamarts
        )
    }

    /// Whether the entry has the Sign in with Microsoft Entra ID section ([`EntraSignIn`]): the
    /// sources that take an organizational account's token.
    fn entra_sign_in(self) -> bool {
        matches!(
            self,
            Source::Fhir
                | Source::BigQueryEntra
                | Source::Intune
                | Source::OData
                | Source::FabricSql
                | Source::FabricSqlAnalytics
                | Source::FabricWarehouse
                | Source::FabricLakehouse
                | Source::Dataverse
                | Source::DataverseLegacy
                | Source::BusinessCentral
                | Source::Kusto
                | Source::KqlDatabase
                | Source::ResourceGraph
                | Source::CostManagement
                | Source::AzureBlob
                | Source::AzureDataLake
                | Source::AzureTable
                | Source::OneLake
                | Source::StarburstEntra
                | Source::AnalysisServices
                | Source::OutlookCalendar
                | Source::SynapseWorkspace
                | Source::Cognite
                | Source::Datamarts
        )
    }

    /// Whether the source is a server instance's web services (an OData URL, a company, Basic).
    fn is_nav(self) -> bool {
        matches!(self, Source::DynamicsNav | Source::BusinessCentralOnPrem)
    }

    /// Whether the source is a Python or R script, run only with the user's allowance.
    fn is_script(self) -> bool {
        matches!(self, Source::PythonScript | Source::RScript)
    }

    /// Whether the source is read from a URL.
    fn is_url(self) -> bool {
        matches!(
            self,
            Source::Web | Source::OData | Source::SharePointFolder | Source::SharePointList | Source::Hdfs
        )
    }

    /// The `kind` of `source.navigate`.
    pub fn kind(self) -> &'static str {
        match self {
            Source::Excel => "excel",
            Source::Csv => "csv",
            Source::Json => "json",
            Source::Xml => "xml",
            Source::Parquet => "parquet",
            Source::Pdf => "pdf",
            Source::Html => "html",
            Source::Access => "access",
            Source::Sqlite => "sqlite",
            Source::DuckDb => "duckdb",
            Source::Zip => "zip",
            Source::Folder => "folder",
            Source::Sql => "sqlserver",
            Source::Postgres => "postgresql",
            Source::MySql => "mysql",
            Source::MariaDb => "mariadb",
            Source::SingleStore => "singlestore",
            Source::Db2 => "db2",
            Source::Informix => "informix",
            Source::Hana => "saphana",
            Source::Exasol => "exasol",
            Source::Spark => "spark",
            Source::Impala => "impala",
            Source::HiveLlap => "hivellap",
            Source::AzureHiveLlap => "azurehivellap",
            Source::AzureSql | Source::AzureSynapse | Source::AzureSqlMi => "sqlserver",
            Source::AzurePostgres => "azure_postgresql",
            Source::AzureMySql => "azure_mysql",
            Source::AzureHorizonDb => "azure_horizondb",
            Source::Redshift => "amazon_redshift",
            Source::Vertica => "vertica",
            Source::ClickHouse => "clickhouse",
            Source::Starburst => "starburst",
            Source::Snowflake => "snowflake",
            Source::Databricks => "databricks",
            Source::BigQuery => "bigquery",
            Source::BigQueryEntra => "bigquery_entra",
            Source::GoogleSheets => "googlesheets",
            Source::GoogleAnalytics => "googleanalytics",
            Source::Kusto => "kusto",
            Source::KqlDatabase => "kql_database",
            Source::Dataverse => "dataverse",
            Source::AzureBlob | Source::AzureDataLake | Source::AzureTable | Source::AzureHdInsight => {
                "azurestorage"
            }
            Source::CosmosDb => "cosmosdb",
            Source::ResourceGraph => "resourcegraph",
            Source::DataverseLegacy => "dataverse_legacy",
            Source::BusinessCentral => "business_central",
            Source::SalesforceObjects | Source::SalesforceReports => "salesforce",
            Source::Web => "web",
            Source::OData => "odata",
            Source::SharePointFolder => "sharepoint_folder",
            Source::SharePointList => "sharepoint_list",
            Source::Hdfs => "hdfs",
            Source::Oracle => "oracle",
            Source::Netezza => "netezza",
            Source::StarburstEntra => "starburst_entra",
            Source::CosmosDbV2 => "cosmosdb_v2",
            Source::BusinessCentralOnPrem => "business_central_onprem",
            Source::ActiveDirectory => "activedirectory",
            Source::AmazonS3 => "amazons3",
            Source::OleDb => "oledb",
            Source::FabricSql => "fabric_sql",
            Source::FabricWarehouse => "fabric_warehouse",
            Source::FabricLakehouse => "fabric_lakehouse",
            Source::FabricSqlAnalytics => "fabric_sql_analytics",
            Source::OneLake => "onelake",
            Source::AmazonAthena => "amazonathena",
            Source::DeltaSharing => "deltasharing",
            Source::OpenSearch => "opensearch",
            Source::AmazonOpenSearch => "amazon_opensearch",
            Source::Elasticsearch => "elasticsearch",
            Source::Fhir => "fhir",
            Source::Intune => "intune",
            Source::CostManagement => "costmanagement",
            Source::OutlookCalendar => "outlook_calendar",
            Source::AtScale => "atscale",
            Source::AnalysisServices => "analysisservices",
            Source::Smartsheet => "smartsheet",
            Source::SynapseWorkspace => "synapse_workspace",
            Source::DataVirtuality => "datavirtuality",
            Source::Sdmx => "sdmx",
            Source::Cognite => "cognite",
            Source::Datamarts => "datamarts",
            Source::Odbc => "odbc",
            Source::DynamicsNav => "dynamics_nav",
            Source::PythonScript => "python",
            Source::RScript => "r",
        }
    }

    /// The source of that English name.
    pub fn named(name: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|s| s.text(Lang::En) == name)
    }

    /// Whether the source is one that `search` looks for: every word in its name, in the window's language or in
    /// English, or in what it says of itself.
    fn found(self, search: &str, l: Lang) -> bool {
        let text = crate::palette::fold(&format!(
            "{} {} {}",
            self.text(l),
            self.text(Lang::En),
            self.about(l)
        ));
        crate::palette::fold(search)
            .split_whitespace()
            .all(|w| text.contains(w))
    }

    pub fn text(self, l: Lang) -> &'static str {
        match self {
            Source::Excel => l.t("Excel workbook", "Classeur Excel"),
            Source::Csv => l.t("Text/CSV", "Texte/CSV"),
            Source::Json => "JSON",
            Source::Xml => "XML",
            Source::Parquet => "Parquet",
            Source::Pdf => "PDF",
            Source::Html => l.t("Web page (file)", "Page Web (fichier)"),
            Source::Access => l.t("Access database", "Base de données Access"),
            Source::Sqlite => l.t("SQLite database", "Base de données SQLite"),
            Source::DuckDb => l.t("DuckDB database", "Base de données DuckDB"),
            Source::Zip => l.t("ZIP archive", "Archive ZIP"),
            Source::Folder => l.t("Folder", "Dossier"),
            Source::Sql => l.t("SQL Server database", "Base de données SQL Server"),
            Source::Postgres => l.t("PostgreSQL database", "Base de données PostgreSQL"),
            Source::MySql => l.t("MySQL database", "Base de données MySQL"),
            Source::MariaDb => "MariaDB",
            Source::SingleStore => "SingleStore",
            Source::Db2 => l.t("IBM Db2 database", "Base de données IBM Db2"),
            Source::Informix => l.t("IBM Informix database", "Base de données IBM Informix"),
            Source::Hana => l.t("SAP HANA database", "Base de données SAP HANA"),
            Source::Exasol => "Exasol",
            Source::Spark => "Spark",
            Source::Impala => "Impala",
            Source::HiveLlap => "Hive LLAP",
            Source::AzureHiveLlap => "Azure HDInsight Interactive Query",
            Source::AzureSql => l.t("Azure SQL database", "Base de données Azure SQL"),
            Source::AzureSynapse => l.t("Azure Synapse Analytics SQL", "Azure Synapse Analytics SQL"),
            Source::AzureSqlMi => l.t("Azure SQL Managed Instance", "Azure SQL Managed Instance"),
            Source::AzurePostgres => l.t("Azure Database for PostgreSQL", "Azure Database pour PostgreSQL"),
            Source::AzureMySql => l.t("Azure Database for MySQL", "Azure Database pour MySQL"),
            Source::AzureHorizonDb => "Azure HorizonDB",
            Source::Redshift => "Amazon Redshift",
            Source::Vertica => "Vertica",
            Source::ClickHouse => "ClickHouse",
            Source::Starburst => "Starburst",
            Source::Snowflake => "Snowflake",
            Source::Databricks => "Databricks",
            Source::BigQuery => "Google BigQuery",
            Source::BigQueryEntra => "Google BigQuery (Microsoft Entra ID)",
            Source::GoogleSheets => "Google Sheets",
            Source::GoogleAnalytics => "Google Analytics",
            Source::Kusto => "Azure Data Explorer (Kusto)",
            Source::KqlDatabase => l.t("KQL database in Fabric", "Base de données KQL dans Fabric"),
            Source::Dataverse => "Dataverse",
            Source::AzureBlob => "Azure Blob Storage",
            Source::AzureDataLake => "Azure Data Lake Storage Gen2",
            Source::AzureTable => "Azure Table Storage",
            Source::AzureHdInsight => "Azure HDInsight (HDFS)",
            Source::CosmosDb => "Azure Cosmos DB",
            Source::ResourceGraph => "Azure Resource Graph",
            Source::DataverseLegacy => l.t("Common Data Service (legacy)", "Common Data Service (hérité)"),
            Source::BusinessCentral => "Dynamics 365 Business Central",
            Source::SalesforceObjects => l.t("Salesforce objects", "Objets Salesforce"),
            Source::SalesforceReports => l.t("Salesforce reports", "Rapports Salesforce"),
            Source::Web => "Web",
            Source::OData => l.t("OData feed", "Flux OData"),
            Source::SharePointFolder => l.t("SharePoint folder", "Dossier SharePoint"),
            Source::SharePointList => l.t("SharePoint list", "Liste SharePoint"),
            Source::Hdfs => l.t("Hadoop File (HDFS)", "Fichier Hadoop (HDFS)"),
            Source::Oracle => l.t("Oracle database", "Base de données Oracle"),
            Source::Netezza => "IBM Netezza",
            Source::StarburstEntra => "Starburst (Microsoft Entra ID)",
            Source::CosmosDbV2 => "Azure Cosmos DB v2",
            Source::BusinessCentralOnPrem => l.t(
                "Dynamics 365 Business Central (on-premises)",
                "Dynamics 365 Business Central (local)",
            ),
            Source::ActiveDirectory => "Active Directory",
            Source::AmazonS3 => "Amazon S3",
            Source::OleDb => "OLE DB",
            Source::FabricSql => l.t("SQL database in Fabric", "Base de données SQL dans Fabric"),
            Source::FabricWarehouse => l.t("Warehouse in Fabric", "Entrepôt dans Fabric"),
            Source::FabricLakehouse => l.t("Lakehouse in Fabric", "Lakehouse dans Fabric"),
            Source::FabricSqlAnalytics => l.t(
                "Fabric SQL analytics endpoint",
                "Point de terminaison d'analytique SQL Fabric",
            ),
            Source::OneLake => l.t("OneLake Files", "Fichiers OneLake"),
            Source::AmazonAthena => "Amazon Athena",
            Source::DeltaSharing => "Delta Sharing",
            Source::OpenSearch => "OpenSearch Project",
            Source::AmazonOpenSearch => "Amazon OpenSearch Service",
            Source::Elasticsearch => "Elasticsearch",
            Source::Fhir => "FHIR",
            Source::Intune => l.t("Intune Data Warehouse (v2)", "Entrepôt de données Intune (v2)"),
            Source::CostManagement => "Azure Cost Management",
            Source::OutlookCalendar => l.t("Microsoft Outlook Calendar", "Calendrier Microsoft Outlook"),
            Source::AtScale => l.t("AtScale cubes", "Cubes AtScale"),
            Source::AnalysisServices => l.t(
                "SQL Server Analysis Services database",
                "Base de données SQL Server Analysis Services",
            ),
            Source::Smartsheet => "Smartsheet",
            Source::SynapseWorkspace => l.t(
                "Azure Synapse Analytics workspace",
                "Espace de travail Azure Synapse Analytics",
            ),
            Source::DataVirtuality => "Data Virtuality LDW",
            Source::Sdmx => "SIS-CC SDMX",
            Source::Cognite => "Cognite Data Fusion (OData)",
            Source::Datamarts => l.t("Power BI datamarts", "Datamarts Power BI"),
            Source::Odbc => "ODBC",
            Source::DynamicsNav => "Dynamics NAV",
            Source::PythonScript => l.t("Python script", "Script Python"),
            Source::RScript => l.t("R script", "Script R"),
        }
    }

    fn about(self, l: Lang) -> &'static str {
        match self {
            Source::Excel => l.t(
                "The sheets, tables and named ranges of an Excel workbook (.xlsx, .xlsm, .xlsb, .xls) or an OpenDocument sheet (.ods).",
                "Les feuilles, tableaux et plages nommées d'un classeur Excel (.xlsx, .xlsm, .xlsb, .xls) ou d'une feuille OpenDocument (.ods).",
            ),
            Source::Csv => l.t(
                "A delimited text file (.csv, .tsv, .txt): its delimiter, headers and types are detected.",
                "Un fichier texte délimité (.csv, .tsv, .txt) : son séparateur, ses en-têtes et ses types sont détectés.",
            ),
            Source::Json => l.t(
                "A JSON file: its list of records, or each list and record it holds.",
                "Un fichier JSON : sa liste d'enregistrements, ou chaque liste et enregistrement qu'il contient.",
            ),
            Source::Xml => l.t(
                "An XML file: its root element and each nested element as a table, named by its path. Documents that declare a DTD are not read.",
                "Un fichier XML : son élément racine et chaque élément imbriqué sous forme de table, nommés par leur chemin. Les documents qui déclarent une DTD ne sont pas lus.",
            ),
            Source::Parquet => l.t(
                "A Parquet file: its columns, typed by the file. A nested column (a record or a list) is left out until a step of Transform data expands it.",
                "Un fichier Parquet : ses colonnes, typées par le fichier. Une colonne imbriquée (un enregistrement ou une liste) est laissée de côté tant qu'une étape de Transformer les données ne la développe pas.",
            ),
            Source::Html => l.t(
                "The tables of a web page saved on the disk (.html, .htm). A program's export named .xls that is a web page inside opens with Excel workbook.",
                "Les tableaux d'une page Web enregistrée sur le disque (.html, .htm). L'export d'un programme nommé .xls qui est en fait une page Web s'ouvre avec Classeur Excel.",
            ),
            Source::Pdf => l.t(
                "The pages of a PDF file, their text in rows and columns, then the tables found in them, read by BIcraft. Files that ask for a password and scanned pages (images only) are not read.",
                "Les pages d'un fichier PDF, leur texte en lignes et colonnes, puis les tables qu'elles contiennent, lus par BIcraft. Les fichiers qui demandent un mot de passe et les pages numérisées (images seules) ne sont pas lus.",
            ),
            Source::Access => l.t(
                "The tables and saved queries of an Access database (.accdb, .mdb), its columns typed by the file. Simple saved queries run (one table or a join, conditions, sorting, DISTINCT, TOP); the others are listed with the reason and their SQL; encrypted or password-protected databases are not read.",
                "Les tables et requêtes enregistrées d'une base de données Access (.accdb, .mdb), ses colonnes typées par le fichier. Les requêtes enregistrées simples sont exécutées (une table ou une jointure, conditions, tri, DISTINCT, TOP) ; les autres sont listées avec la raison et leur SQL ; les bases chiffrées ou protégées par un mot de passe ne sont pas lues.",
            ),
            Source::Sqlite => l.t(
                "The tables and views of a SQLite database file (.db, .sqlite, .sqlite3, .db3), read by BIcraft without a driver; columns typed by their declared types. A view runs when its SQL is among what BIcraft reads (joins, filters, groups, sorts, subqueries); another is listed with the reason.",
                "Les tables et vues d'un fichier de base de données SQLite (.db, .sqlite, .sqlite3, .db3), lu par BIcraft sans pilote ; colonnes typées par leurs types déclarés. Une vue est exécutée quand son SQL fait partie de ce que BIcraft lit (jointures, filtres, groupes, tris, sous-requêtes) ; une autre est listée avec la raison.",
            ),
            Source::DuckDb => l.t(
                "The tables and views of a DuckDB database file (.duckdb, .db), schema by schema, read by BIcraft without a driver; columns typed by the file. A view runs when its SQL is among what BIcraft reads (joins, filters, groups, sorts, subqueries); another is listed with the reason. Changes still in the database's .wal file are applied; one BIcraft does not apply (such as a column type changed with a USING expression) asks you to run CHECKPOINT in DuckDB first.",
                "Les tables et vues d'un fichier de base de données DuckDB (.duckdb, .db), schéma par schéma, lu par BIcraft sans pilote ; colonnes typées par le fichier. Une vue est exécutée quand son SQL fait partie de ce que BIcraft lit (jointures, filtres, groupes, tris, sous-requêtes) ; une autre est listée avec la raison. Les modifications encore dans le fichier .wal de la base sont appliquées ; une modification que BIcraft n'applique pas (comme un changement de type de colonne avec une expression USING) demande d'exécuter d'abord CHECKPOINT dans DuckDB.",
            ),
            Source::Zip => l.t(
                "The files of a ZIP archive (.zip): each file's items as if it were opened alone, and its CSV files appended when their headers are the same. Archives protected by a password are not read.",
                "Les fichiers d'une archive ZIP (.zip) : les éléments de chaque fichier comme s'il était ouvert seul, et ses fichiers CSV ajoutés en une table quand leurs en-têtes sont les mêmes. Les archives protégées par un mot de passe ne sont pas lues.",
            ),
            Source::Folder => l.t(
                "The list of a folder's files, and its CSV files appended into one table.",
                "La liste des fichiers d'un dossier, et ses fichiers CSV ajoutés en une table.",
            ),
            Source::Sql => l.t(
                "The tables and views of a SQL Server or Azure SQL database, or the result of a SQL statement. The login is kept in memory for this session only, never in the file.",
                "Les tables et vues d'une base SQL Server ou Azure SQL, ou le résultat d'une instruction SQL. L'identifiant n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::Postgres => l.t(
                "The tables and views of a PostgreSQL database, or the result of a SQL statement. The connection is encrypted; the user name and password are kept in memory for this session only, never in the file.",
                "Les tables et vues d'une base PostgreSQL, ou le résultat d'une instruction SQL. La connexion est chiffrée ; le nom d'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::MySql => l.t(
                "The tables and views of a MySQL server's databases, or the result of a SQL statement. The connection is encrypted; the user name and password are kept in memory for this session only, never in the file.",
                "Les tables et vues des bases d'un serveur MySQL, ou le résultat d'une instruction SQL. La connexion est chiffrée ; le nom d'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::MariaDb => l.t(
                "The tables and views of a MariaDB server's databases (all of them, or the one typed), through the MySQL connector's client. The connection is encrypted; the user name and password are kept in memory for this session only, never in the file.",
                "Les tables et vues des bases d'un serveur MariaDB (toutes, ou celle saisie), par le client du connecteur MySQL. La connexion est chiffrée ; le nom d'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::SingleStore => l.t(
                "The tables and views of a SingleStore database, through the MySQL connector (SingleStore speaks MySQL's protocol). The connection is encrypted; the user name and password are kept in memory for this session only, never in the file.",
                "Les tables et vues d'une base SingleStore, par le connecteur MySQL (SingleStore parle le protocole de MySQL). La connexion est chiffrée ; le nom d'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::Db2 => l.t(
                "The tables and views of an IBM Db2 database, or the result of a SQL statement. The connection is encrypted (the server's TLS port); the user id and password are kept in memory for this session only, never in the file.",
                "Les tables et vues d'une base IBM Db2, ou le résultat d'une instruction SQL. La connexion est chiffrée (le port TLS du serveur) ; l'identifiant et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::Informix => l.t(
                "The tables and views of an IBM Informix database, or the result of a SQL statement, read over the server's DRDA port (the Db2 connector's protocol). The connection is encrypted; the user id and password are kept in memory for this session only, never in the file.",
                "Les tables et vues d'une base IBM Informix, ou le résultat d'une instruction SQL, lues par le port DRDA du serveur (le protocole du connecteur Db2). La connexion est chiffrée ; l'identifiant et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::Hana => l.t(
                "The tables and views of an SAP HANA database's schemas, or the result of a SQL statement. The connection is encrypted; the user and password are kept in memory for this session only, never in the file.",
                "Les tables et vues des schémas d'une base SAP HANA, ou le résultat d'une instruction SQL. La connexion est chiffrée ; l'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::Exasol => l.t(
                "The tables and views of each schema of an Exasol cluster, over its WebSocket interface. The connection is encrypted unless Encrypted is off; the user and password are kept in memory for this session only, never in the file; the port is 8563 unless given.",
                "Les tables et vues de chaque schéma d'un cluster Exasol, par son interface WebSocket. La connexion est chiffrée sauf si Chiffré est désactivé ; l'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier ; le port est 8563 sauf s'il est indiqué.",
            ),
            Source::Spark => l.t(
                "The tables and views of a Spark cluster's HiveServer2 (Thrift) service, over TCP or HTTP. The connection is encrypted; the user and password are kept in memory for this session only, never in the file.",
                "Les tables et vues du service HiveServer2 (Thrift) d'un cluster Spark, par TCP ou HTTP. La connexion est chiffrée ; l'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::Impala => l.t(
                "The tables and views of each database of an Impala server. The connection is encrypted; the user and password are kept in memory for this session only, never in the file.",
                "Les tables et vues de chaque base d'un serveur Impala. La connexion est chiffrée ; l'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::HiveLlap => l.t(
                "The tables and views of one database of an Apache Hive LLAP server (HiveServer2 over Thrift), over TCP or HTTP. The connection is encrypted; the user and password are kept in memory for this session only, never in the file.",
                "Les tables et vues d'une base d'un serveur Apache Hive LLAP (HiveServer2 par Thrift), par TCP ou HTTP. La connexion est chiffrée ; l'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::AzureHiveLlap => l.t(
                "The tables and views of one database of an Azure HDInsight Interactive Query (Hive LLAP) cluster, over HTTPS. The user and password are kept in memory for this session only, never in the file.",
                "Les tables et vues d'une base d'un cluster Azure HDInsight Interactive Query (Hive LLAP), par HTTPS. L'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::AzureSql => l.t(
                "The tables and views of a database in Azure SQL, or the result of a SQL statement, through the SQL Server connector. The connection is always encrypted; Azure's gateway may hand it to another host, which is followed once.",
                "Les tables et vues d'une base Azure SQL, ou le résultat d'une instruction SQL, par le connecteur SQL Server. La connexion est toujours chiffrée ; la passerelle d'Azure peut la confier à un autre hôte, qui est suivi une fois.",
            ),
            Source::AzureSynapse => l.t(
                "The tables and views of an Azure Synapse Analytics SQL pool (dedicated, or the serverless endpoint), or the result of a SQL statement, through the SQL Server connector over an encrypted connection.",
                "Les tables et vues d'un pool SQL Azure Synapse Analytics (dédié, ou le point de terminaison serverless), ou le résultat d'une instruction SQL, par le connecteur SQL Server sur une connexion chiffrée.",
            ),
            Source::AzureSqlMi => l.t(
                "The tables and views of a database on an Azure SQL managed instance, or the result of a SQL statement, through the SQL Server connector over an encrypted connection. The public endpoint listens on port 3342.",
                "Les tables et vues d'une base d'une instance managée Azure SQL, ou le résultat d'une instruction SQL, par le connecteur SQL Server sur une connexion chiffrée. Le point de terminaison public écoute sur le port 3342.",
            ),
            Source::AzurePostgres => l.t(
                "The tables and views of a database on an Azure Database for PostgreSQL server, through the PostgreSQL connector. The connection is always encrypted, whatever BICRAFT_POSTGRESQL_ENCRYPT says.",
                "Les tables et vues d'une base d'un serveur Azure Database pour PostgreSQL, par le connecteur PostgreSQL. La connexion est toujours chiffrée, quoi que dise BICRAFT_POSTGRESQL_ENCRYPT.",
            ),
            Source::AzureMySql => l.t(
                "The tables and views of an Azure Database for MySQL server's databases, through the MySQL connector. The connection is always encrypted, whatever BICRAFT_MYSQL_ENCRYPT says.",
                "Les tables et vues des bases d'un serveur Azure Database pour MySQL, par le connecteur MySQL. La connexion est toujours chiffrée, quoi que dise BICRAFT_MYSQL_ENCRYPT.",
            ),
            Source::AzureHorizonDb => l.t(
                "The tables and views of a database on an Azure HorizonDB cluster, through the PostgreSQL connector. The connection is always encrypted, whatever BICRAFT_POSTGRESQL_ENCRYPT says; the port is 5432 unless given.",
                "Les tables et vues d'une base d'un cluster Azure HorizonDB, par le connecteur PostgreSQL. La connexion est toujours chiffrée, quoi que dise BICRAFT_POSTGRESQL_ENCRYPT ; le port est 5432 sauf s'il est indiqué.",
            ),
            Source::Redshift => l.t(
                "The tables and views of an Amazon Redshift cluster's or serverless workgroup's database, by schema, through the PostgreSQL connector. The connection is always encrypted, whatever BICRAFT_POSTGRESQL_ENCRYPT says; the port is 5439 unless given.",
                "Les tables et vues d'une base d'un cluster ou d'un groupe de travail sans serveur Amazon Redshift, par schéma, par le connecteur PostgreSQL. La connexion est toujours chiffrée, quoi que dise BICRAFT_POSTGRESQL_ENCRYPT ; le port est 5439 sauf s'il est indiqué.",
            ),
            Source::ClickHouse => l.t(
                "The tables and views of each database of a ClickHouse server, read through its HTTP interface. The connection is HTTPS unless BICRAFT_CLICKHOUSE_ENCRYPT says otherwise; the user name and password are kept in memory for this session only, never in the file; the port is 8443 unless given.",
                "Les tables et vues de chaque base d'un serveur ClickHouse, lues par son interface HTTP. La connexion passe par HTTPS sauf si BICRAFT_CLICKHOUSE_ENCRYPT dit autre chose ; le nom d'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier ; le port est 8443 sauf s'il est indiqué.",
            ),
            Source::Starburst => l.t(
                "The tables and views of each schema of each catalog of a Starburst Enterprise (Trino) server, read through Trino's HTTP client protocol. The connection is HTTPS unless BICRAFT_STARBURST_ENCRYPT says otherwise; the user name and password are kept in memory for this session only, never in the file; the port is 443 unless given.",
                "Les tables et vues de chaque schéma de chaque catalogue d'un serveur Starburst Enterprise (Trino), lues par le protocole client HTTP de Trino. La connexion passe par HTTPS sauf si BICRAFT_STARBURST_ENCRYPT dit autre chose ; le nom d'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier ; le port est 443 sauf s'il est indiqué.",
            ),
            Source::Vertica => l.t(
                "The tables and views of each schema of a Vertica database, through the PostgreSQL connector's client in its Vertica mode. The connection is encrypted unless BICRAFT_POSTGRESQL_ENCRYPT says otherwise; the user name and password are kept in memory for this session only, never in the file; the port is 5433 unless given.",
                "Les tables et vues de chaque schéma d'une base Vertica, par le client du connecteur PostgreSQL dans son mode Vertica. La connexion est chiffrée sauf si BICRAFT_POSTGRESQL_ENCRYPT dit autre chose ; le nom d'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier ; le port est 5433 sauf s'il est indiqué.",
            ),
            Source::Snowflake => l.t(
                "The tables and views of a Snowflake account's databases, read through Snowflake's SQL API with a programmatic access token. The token is kept in memory for this session only, never in the file.",
                "Les tables et vues des bases d'un compte Snowflake, lues par l'API SQL de Snowflake avec un jeton d'accès programmatique. Le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::Databricks => l.t(
                "The tables and views of a Databricks workspace's catalogs, read through a SQL warehouse with a personal access token. The token is kept in memory for this session only, never in the file.",
                "Les tables et vues des catalogues d'un espace de travail Databricks, lues par un entrepôt SQL avec un jeton d'accès personnel. Le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::BigQuery => l.t(
                "The tables and views of each dataset of the Google Cloud projects a token can read, through BigQuery's REST API with an OAuth access token. Queries run and are billed in the billing project. The token is kept in memory for this session only, never in the file.",
                "Les tables et vues de chaque jeu de données des projets Google Cloud qu'un jeton peut lire, par l'API REST de BigQuery avec un jeton d'accès OAuth. Les requêtes s'exécutent et sont facturées dans le projet de facturation. Le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::GoogleSheets => l.t(
                "The sheets of a Google Sheets spreadsheet, exported as a workbook (at most 10 MB) through the Google Drive API with an OAuth access token. Type the spreadsheet's address (https://docs.google.com/spreadsheets/d/…). The token is kept in memory for this session only, never in the file.",
                "Les feuilles d'une feuille de calcul Google Sheets, exportée comme classeur (10 Mo au plus) par l'API Google Drive avec un jeton d'accès OAuth. Saisissez l'adresse de la feuille de calcul (https://docs.google.com/spreadsheets/d/…). Le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::GoogleAnalytics => l.t(
                "Reports on the Google Analytics 4 properties an OAuth access token can read (analytics.readonly), through Google's Analytics Data API. Connect without a property to list the accounts' properties; type a property's id to list its dimensions and measures; add their API names (comma-separated) to load one report. Universal Analytics properties are not supported. The token is kept in memory for this session only, never in the file.",
                "Des rapports sur les propriétés Google Analytics 4 qu'un jeton d'accès OAuth peut lire (analytics.readonly), par l'API Analytics Data de Google. Connectez-vous sans propriété pour lister les propriétés des comptes ; saisissez l'identifiant d'une propriété pour lister ses dimensions et mesures ; ajoutez leurs noms d'API (séparés par des virgules) pour charger un rapport. Les propriétés Universal Analytics ne sont pas prises en charge. Le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::KqlDatabase => l.t(
                "The tables of a KQL database of Microsoft Fabric, read in KQL at the database's query URI with a Microsoft Entra access token: the token typed here, or the sign-in below. The token is kept in memory for this session only, never in the file.",
                "Les tables d'une base de données KQL de Microsoft Fabric, lues en KQL à l'URI de requête de la base avec un jeton d'accès Microsoft Entra : le jeton saisi ici, ou la connexion ci-dessous. Le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::Kusto => l.t(
                "The tables of each database of an Azure Data Explorer cluster, read through its REST API in KQL with a Microsoft Entra access token: the token typed here, or the cluster's sign-in (Sign in with Microsoft Entra ID, below). The token is kept in memory for this session only, never in the file.",
                "Les tables de chaque base d'un cluster Azure Data Explorer, lues par son API REST en KQL avec un jeton d'accès Microsoft Entra : le jeton saisi ici, ou la session ouverte pour le cluster (Se connecter avec Microsoft Entra ID, ci-dessous). Le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::Dataverse => l.t(
                "The tables of a Dataverse environment (Power Platform), read through its read-only SQL (TDS) endpoint by the SQL Server connector. It signs in with Microsoft Entra ID only: sign in to the environment first (Sign in with Microsoft Entra ID, below).",
                "Les tables d'un environnement Dataverse (Power Platform), lues par son point de terminaison SQL (TDS) en lecture seule, par le connecteur SQL Server. La connexion se fait uniquement avec Microsoft Entra ID : connectez-vous d'abord à l'environnement (Se connecter avec Microsoft Entra ID, ci-dessous).",
            ),
            Source::AzureBlob => l.t(
                "The containers of an Azure Storage account and their files, read through the Blob service's REST API; with a container named, its files and its CSV files appended. A file's content is read when a query uses it.",
                "Les conteneurs d'un compte Azure Storage et leurs fichiers, lus par l'API REST du service Blob ; avec un conteneur nommé, ses fichiers et ses fichiers CSV ajoutés. Le contenu d'un fichier est lu quand une requête l'utilise.",
            ),
            Source::AzureDataLake => l.t(
                "The files under a folder of an Azure Data Lake Storage Gen2 filesystem, subfolders included, and its CSV files appended. A file's content is read when a query uses it.",
                "Les fichiers d'un dossier d'un système de fichiers Azure Data Lake Storage Gen2, sous-dossiers compris, et ses fichiers CSV ajoutés. Le contenu d'un fichier est lu quand une requête l'utilise.",
            ),
            Source::AzureTable => l.t(
                "The tables of an Azure Storage account, read through the Table service's REST API. Each table gives PartitionKey, RowKey, Timestamp and Content, a record of the entity's other properties to expand. An entity is read when a query uses its table.",
                "Les tables d'un compte Azure Storage, lues par l'API REST du service Table. Chaque table donne PartitionKey, RowKey, Timestamp et Content, un enregistrement des autres propriétés de l'entité, à développer. Les entités sont lues quand une requête utilise leur table.",
            ),
            Source::AzureHdInsight => l.t(
                "The containers of the storage account behind an HDInsight cluster and their files, read through the Blob service's REST API; with a container named, its files and its CSV files appended.",
                "Les conteneurs du compte de stockage d'un cluster HDInsight et leurs fichiers, lus par l'API REST du service Blob ; avec un conteneur nommé, ses fichiers et ses fichiers CSV ajoutés.",
            ),
            Source::CosmosDb => l.t(
                "The collections of each database of an Azure Cosmos DB account (NoSQL API), read through its REST API with the account key. Each collection gives one Document record per document, to expand. The key is kept in memory for this session only, never in the file.",
                "Les collections de chaque base d'un compte Azure Cosmos DB (API NoSQL), lues par son API REST avec la clé du compte. Chaque collection donne un enregistrement Document par document, à développer. La clé n'est gardée qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::ResourceGraph => l.t(
                "The result of an Azure Resource Graph query (KQL) over the Azure resources a Microsoft Entra account can read, through Resource Graph's REST API: the token typed here, or the sign-in (Sign in with Microsoft Entra ID, below). The token is kept in memory for this session only, never in the file.",
                "Le résultat d'une requête Azure Resource Graph (KQL) sur les ressources Azure qu'un compte Microsoft Entra peut lire, par l'API REST de Resource Graph : le jeton saisi ici, ou la session ouverte (Se connecter avec Microsoft Entra ID, ci-dessous). Le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::DataverseLegacy => l.t(
                "The tables of a Dataverse environment read through its Web API (OData), with a text label column added for each choice field. It signs in with Microsoft Entra ID only: sign in to the environment's URL first (Sign in with Microsoft Entra ID, below).",
                "Les tables d'un environnement Dataverse lues par son API web (OData), avec une colonne de libellé ajoutée pour chaque champ de choix. La connexion se fait uniquement avec Microsoft Entra ID : connectez-vous d'abord à l'URL de l'environnement (Se connecter avec Microsoft Entra ID, ci-dessous).",
            ),
            Source::BusinessCentral => l.t(
                "The tables of the standard API (v2.0) of each company of a Business Central online environment, read through its OData API. It signs in with Microsoft Entra ID only: sign in to https://api.businesscentral.dynamics.com/ first (Sign in with Microsoft Entra ID, below).",
                "Les tables de l'API standard (v2.0) de chaque société d'un environnement Business Central en ligne, lues par son API OData. La connexion se fait uniquement avec Microsoft Entra ID : connectez-vous d'abord à https://api.businesscentral.dynamics.com/ (Se connecter avec Microsoft Entra ID, ci-dessous).",
            ),
            Source::SalesforceObjects => l.t(
                "The objects of a Salesforce org, read through Salesforce's REST API with typed columns: the token typed here, or the org's sign-in (Sign in to a data source, in the command palette). Relationship columns are not added. The token is kept in memory for this session only, never in the file.",
                "Les objets d'une organisation Salesforce, lus par l'API REST de Salesforce avec des colonnes typées : le jeton saisi ici, ou la session ouverte pour l'organisation (Se connecter à une source de données, dans la palette de commandes). Les colonnes de relation ne sont pas ajoutées. Le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::SalesforceReports => l.t(
                "The tabular reports of a Salesforce org, run through its reports API: each gives its detail rows, at most 2,000. Summary and matrix reports are not supported. Same sign-in as Salesforce objects.",
                "Les rapports tabulaires d'une organisation Salesforce, exécutés par son API de rapports : chacun donne ses lignes de détail, 2 000 au plus. Les rapports récapitulatifs et matriciels ne sont pas pris en charge. Même connexion que pour les objets Salesforce.",
            ),
            Source::Web => l.t(
                "A JSON document or a delimited text file at an http or https address. Web pages (HTML) are not read.",
                "Un document JSON ou un fichier texte délimité à une adresse http ou https. Les pages web (HTML) ne sont pas lues.",
            ),
            Source::OData => l.t(
                "The entity sets of an OData service (JSON, OData v4); column choices, filters, sorts and first rows are sent to the service.",
                "Les ensembles d'entités d'un service OData (JSON, OData v4) ; les choix de colonnes, filtres, tris et premières lignes sont transmis au service.",
            ),
            Source::SharePointFolder => l.t(
                "Every file of a SharePoint site's document libraries, subfolders included, and its CSV files appended. Type the site's root address.",
                "Tous les fichiers des bibliothèques de documents d'un site SharePoint, sous-dossiers compris, et ses fichiers CSV ajoutés. Saisissez l'adresse racine du site.",
            ),
            Source::SharePointList => l.t(
                "The lists of a SharePoint site and their items. Type the site's root address, not a list's.",
                "Les listes d'un site SharePoint et leurs éléments. Saisissez l'adresse racine du site, pas celle d'une liste.",
            ),
            Source::Hdfs => l.t(
                "Every file of a Hadoop folder, subfolders included, and its CSV files appended, through the name node's WebHDFS REST API. Type its http or https address and the folder (http://host:9870/folder). No Kerberos.",
                "Tous les fichiers d'un dossier Hadoop, sous-dossiers compris, et ses fichiers CSV ajoutés, par l'API REST WebHDFS du nœud de noms. Saisissez son adresse http ou https et le dossier (http://hôte:9870/dossier). Pas de Kerberos.",
            ),
            Source::Oracle => l.t(
                "The tables and views of an Oracle database's schemas (outside the schemas Oracle maintains), or the result of a SQL statement, read by BIcraft's own Oracle client without Oracle's software. The connection is encrypted for a tcps:// server; the user and password are kept in memory for this session only, never in the file; the port is 1521 unless given.",
                "Les tables et vues des schémas d'une base Oracle (hors schémas qu'Oracle gère), ou le résultat d'une instruction SQL, lues par le client Oracle de BIcraft, sans logiciel d'Oracle. La connexion est chiffrée pour un serveur tcps:// ; l'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier ; le port est 1521 sauf s'il est indiqué.",
            ),
            Source::Netezza => l.t(
                "The tables and views of an IBM Netezza database, by schema. The connection takes the PostgreSQL connector's encryption settings; the user and password are kept in memory for this session only, never in the file; the port is 5480 unless given.",
                "Les tables et vues d'une base IBM Netezza, par schéma. La connexion suit les réglages de chiffrement du connecteur PostgreSQL ; l'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier ; le port est 5480 sauf s'il est indiqué.",
            ),
            Source::StarburstEntra => l.t(
                "The tables and views of each schema of each catalog of a Starburst Enterprise server secured by Microsoft Entra ID, read through Trino's HTTP client protocol with an access token for the server: the token typed here, or the server's sign-in (Sign in with Microsoft Entra ID, below). The token is kept in memory for this session only, never in the file; the port is 443 unless given.",
                "Les tables et vues de chaque schéma de chaque catalogue d'un serveur Starburst Enterprise sécurisé par Microsoft Entra ID, lues par le protocole client HTTP de Trino avec un jeton d'accès pour le serveur : le jeton saisi ici, ou la session ouverte pour le serveur (Se connecter avec Microsoft Entra ID, ci-dessous). Le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier ; le port est 443 sauf s'il est indiqué.",
            ),
            Source::CosmosDbV2 => l.t(
                "The containers of each database of an Azure Cosmos DB account (NoSQL API), read through its REST API with the account key: each container gives one column per property holding text, numbers or logicals in its first 1,000 documents (objects and arrays are left out). The key is kept in memory for this session only, never in the file.",
                "Les conteneurs de chaque base d'un compte Azure Cosmos DB (API NoSQL), lus par son API REST avec la clé du compte : chaque conteneur donne une colonne par propriété contenant du texte, des nombres ou des valeurs logiques dans ses 1 000 premiers documents (les objets et tableaux sont laissés de côté). La clé n'est gardée qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::BusinessCentralOnPrem => l.t(
                "The web services a company of a Business Central on-premises server instance publishes, read through its OData V4 endpoint with a Basic credential (a user name and a password or web service access key). Windows sign-in is not supported.",
                "Les services web que publie une société d'une instance de serveur Business Central local, lus par son point de terminaison OData V4 avec des informations d'identification de base (un nom d'utilisateur et un mot de passe ou une clé d'accès au service web). La connexion Windows n'est pas prise en charge.",
            ),
            Source::ActiveDirectory => l.t(
                "The objects of each domain of an Active Directory forest, by category (users, groups, computers…), read over LDAP inside TLS (LDAPS, port 636). Each object gives a record of its attributes, to expand. The user and password are kept in memory for this session only, never in the file.",
                "Les objets de chaque domaine d'une forêt Active Directory, par catégorie (utilisateurs, groupes, ordinateurs…), lus par LDAP dans TLS (LDAPS, port 636). Chaque objet donne un enregistrement de ses attributs, à développer. L'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::AmazonS3 => l.t(
                "The buckets an AWS access key can read, or the files of one bucket or folder, read through Amazon S3's REST API, each request signed with the key. A file's content is read when a query uses it. The secret access key is kept in memory for this session only, never in the file.",
                "Les compartiments qu'une clé d'accès AWS peut lire, ou les fichiers d'un compartiment ou d'un dossier, lus par l'API REST d'Amazon S3, chaque requête signée avec la clé. Le contenu d'un fichier est lu quand une requête l'utilise. La clé d'accès secrète n'est gardée qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::OleDb => l.t(
                "The tables and views of a database reached by an OLE DB connection string, by schema, or the result of a SQL statement. BIcraft loads no OLE DB provider: it reads through its own connector for the provider the string names (SQL Server's providers, or the provider for ODBC with a driver BIcraft stands in for); another provider, an Access file or an Analysis Services endpoint is refused.",
                "Les tables et vues d'une base atteinte par une chaîne de connexion OLE DB, par schéma, ou le résultat d'une instruction SQL. BIcraft ne charge aucun fournisseur OLE DB : il lit par son propre connecteur pour le fournisseur que nomme la chaîne (les fournisseurs de SQL Server, ou le fournisseur pour ODBC avec un pilote que BIcraft remplace) ; un autre fournisseur, un fichier Access ou un point de terminaison Analysis Services est refusé.",
            ),
            Source::FabricWarehouse => l.t(
                "The warehouses your organizational account reaches in Microsoft Fabric, listed by the Fabric REST API: open a workspace, then a warehouse, to load its tables and views, read by the SQL Server connector. Microsoft Entra ID only: sign in to api.fabric.microsoft.com and fabric.microsoft.com below.",
                "Les entrepôts que votre compte professionnel atteint dans Microsoft Fabric, listés par l'API REST de Fabric : ouvrez un espace de travail, puis un entrepôt, pour charger ses tables et vues, lues par le connecteur SQL Server. Microsoft Entra ID seulement : connectez-vous ci-dessous à api.fabric.microsoft.com et à fabric.microsoft.com.",
            ),
            Source::FabricLakehouse => l.t(
                "The lakehouses your organizational account reaches in Microsoft Fabric, listed by the Fabric REST API: open a workspace, then a lakehouse, to load the tables and views of its SQL analytics endpoint, read by the SQL Server connector. Microsoft Entra ID only: sign in to api.fabric.microsoft.com and fabric.microsoft.com below.",
                "Les lakehouses que votre compte professionnel atteint dans Microsoft Fabric, listés par l'API REST de Fabric : ouvrez un espace de travail, puis un lakehouse, pour charger les tables et vues de son point de terminaison d'analytique SQL, lues par le connecteur SQL Server. Microsoft Entra ID seulement : connectez-vous ci-dessous à api.fabric.microsoft.com et à fabric.microsoft.com.",
            ),
            Source::FabricSql => l.t(
                "The tables and views of a SQL database in a Microsoft Fabric workspace, found through the Fabric REST API and read by the SQL Server connector at the database's own SQL endpoint. It signs in with Microsoft Entra ID only: sign in to api.fabric.microsoft.com and fabric.microsoft.com first (Sign in with Microsoft Entra ID, below).",
                "Les tables et vues d'une base de données SQL d'un espace de travail Microsoft Fabric, trouvée par l'API REST de Fabric et lue par le connecteur SQL Server à son propre point de terminaison SQL. La connexion se fait uniquement avec Microsoft Entra ID : connectez-vous d'abord à api.fabric.microsoft.com et à fabric.microsoft.com (Se connecter avec Microsoft Entra ID, ci-dessous).",
            ),
            Source::FabricSqlAnalytics => l.t(
                "The tables and views of a lakehouse's or warehouse's SQL analytics endpoint in a Microsoft Fabric workspace, read by the SQL Server connector. It signs in with Microsoft Entra ID only: sign in to api.fabric.microsoft.com and fabric.microsoft.com first (Sign in with Microsoft Entra ID, below).",
                "Les tables et vues du point de terminaison d'analytique SQL d'un lakehouse ou d'un entrepôt d'un espace de travail Microsoft Fabric, lues par le connecteur SQL Server. La connexion se fait uniquement avec Microsoft Entra ID : connectez-vous d'abord à api.fabric.microsoft.com et à fabric.microsoft.com (Se connecter avec Microsoft Entra ID, ci-dessous).",
            ),
            Source::OneLake => l.t(
                "The files under a OneLake folder (a Fabric workspace's item), subfolders included, and its CSV files appended, read through OneLake's Data Lake Storage endpoint with a Microsoft Entra token for Azure Storage. The token is kept in memory for this session only, never in the file.",
                "Les fichiers d'un dossier OneLake (un élément d'un espace de travail Fabric), sous-dossiers compris, et ses fichiers CSV ajoutés, lus par le point de terminaison Data Lake Storage de OneLake avec un jeton Microsoft Entra pour Azure Storage. Le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::AmazonAthena => l.t(
                "The tables and views of each database of each data catalog an Amazon Athena data source name (DSN) reaches, read through Athena's API by BIcraft's own client, each request signed with an AWS access key; no ODBC driver is loaded, only the DSN's settings are read. The secret access key is kept in memory for this session only, never in the file.",
                "Les tables et vues de chaque base de chaque catalogue de données qu'atteint un nom de source de données (DSN) Amazon Athena, lues par l'API d'Athena avec le client de BIcraft, chaque requête signée avec une clé d'accès AWS ; aucun pilote ODBC n'est chargé, seuls les réglages du DSN sont lus. La clé d'accès secrète n'est gardée qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::DeltaSharing => l.t(
                "The tables of each schema of each share a Delta Sharing server offers, read through the open Delta Sharing protocol with the bearer token of the provider's profile file; a table's Parquet files are fetched from the addresses the server gives, without the token. The token is kept in memory for this session only, never in the file.",
                "Les tables de chaque schéma de chaque partage qu'offre un serveur Delta Sharing, lues par le protocole ouvert Delta Sharing avec le jeton du fichier de profil du fournisseur ; les fichiers Parquet d'une table sont téléchargés aux adresses que donne le serveur, sans le jeton. Le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::OpenSearch | Source::AmazonOpenSearch => l.t(
                "The indexes of an OpenSearch cluster, read through its SQL plugin's REST API, page by page. It signs in anonymously, with a user name and password, or with an AWS access key; a password or key is sent over HTTPS only and kept in memory for this session only, never in the file.",
                "Les index d'un cluster OpenSearch, lus page par page par l'API REST de son plugin SQL. La connexion est anonyme, par nom d'utilisateur et mot de passe, ou par clé d'accès AWS ; un mot de passe ou une clé n'est envoyé qu'en HTTPS et n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::Elasticsearch => l.t(
                "The indexes and aliases of an Elasticsearch cluster, read through its SQL REST API, page by page. It signs in anonymously or with a user name and password; a password is sent over HTTPS only and kept in memory for this session only, never in the file. With a key column name, each document's identifier comes first in that column, read through the search API.",
                "Les index et alias d'un cluster Elasticsearch, lus page par page par son API REST SQL. La connexion est anonyme ou par nom d'utilisateur et mot de passe ; un mot de passe n'est envoyé qu'en HTTPS et n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier. Avec un nom de colonne clé, l'identifiant de chaque document vient en premier dans cette colonne, lu par l'API de recherche.",
            ),
            Source::BigQueryEntra => l.t(
                "The tables and views of each dataset of the Google Cloud projects a Microsoft Entra account can read, through BigQuery's REST API. The Entra access token (typed here, or the sign-in) is exchanged for a Google token at Google's Security Token Service, through a Google workforce pool that trusts your Entra application. Queries run and are billed in the billing project. Tokens are kept in memory for this session only, never in the file.",
                "Les tables et vues de chaque jeu de données des projets Google Cloud qu'un compte Microsoft Entra peut lire, par l'API REST de BigQuery. Le jeton d'accès Entra (saisi ici, ou la connexion) est échangé contre un jeton Google auprès du Security Token Service de Google, par un pool d'identités de personnel Google qui fait confiance à votre application Entra. Les requêtes s'exécutent et sont facturées dans le projet de facturation. Les jetons ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::Fhir => l.t(
                "The resource types a FHIR server searches (HL7 FHIR R4, JSON), or the one a search query names, each read page by page through its RESTful API, one row per resource. It signs in anonymously or with an organizational account (an access token typed here, or the sign-in), kept in memory for this session only, never in the file. A column of the model cannot hold records, lists or nested tables: the Navigator names such columns, to expand or remove with Transform data before loading.",
                "Les types de ressources que cherche un serveur FHIR (HL7 FHIR R4, JSON), ou celui que nomme une requête de recherche, chacun lu page par page par son API RESTful, une ligne par ressource. La connexion est anonyme ou par un compte professionnel (un jeton d'accès saisi ici, ou la connexion), gardé en mémoire pour cette session seulement, jamais dans le fichier. Une colonne du modèle ne peut pas contenir d'enregistrements, de listes ou de tables imbriquées : le Navigateur nomme ces colonnes, à développer ou supprimer avec Transformer les données avant le chargement.",
            ),
            Source::Intune => l.t(
                "The entity collections of the Intune Data Warehouse, read through its OData feed page by page. It signs in with an organizational account (Microsoft Entra ID) only: an access token typed here, kept in memory for this session only, never in the file, or the sign-in to the feed's URL. Filters on DateKey or RowLastModifiedDateTimeUTC, the only ones the warehouse accepts, are sent to it; BIcraft applies other filters, and sorts, once the rows are read.",
                "Les collections d'entités de l'entrepôt de données Intune, lues page par page par son flux OData. La connexion se fait uniquement avec un compte professionnel (Microsoft Entra ID) : un jeton d'accès saisi ici, gardé en mémoire pour cette session seulement, jamais dans le fichier, ou la session ouverte pour l'URL du flux. Les filtres sur DateKey ou RowLastModifiedDateTimeUTC, les seuls que l'entrepôt accepte, lui sont transmis ; BIcraft applique les autres filtres, et les tris, une fois les lignes lues.",
            ),
            Source::CostManagement => l.t(
                "The cost tables of an Azure billing scope (an enrollment, a billing account or a billing profile), read through the Consumption REST API with a Microsoft Entra token for Azure Resource Manager, the one Azure Resource Graph uses: the sign-in below. The tables are listed without reading them; Usage details, Price sheets and the Billing Profile Id scope are not supported.",
                "Les tables de coûts d'une étendue de facturation Azure (une inscription, un compte de facturation ou un profil de facturation), lues par l'API REST Consumption avec un jeton Microsoft Entra pour Azure Resource Manager, celui qu'utilise Azure Resource Graph : la connexion ci-dessous. Les tables sont listées sans être lues ; les détails d'utilisation, les grilles tarifaires et l'étendue ID du profil de facturation ne sont pas pris en charge.",
            ),
            Source::OutlookCalendar => l.t(
                "The signed-in user's calendars and their events, read through Microsoft Graph's REST API page by page. It signs in with Microsoft Entra ID only (the sign-in below, to https://graph.microsoft.com/), kept in memory for this session only, never in the file.",
                "Les calendriers de l'utilisateur connecté et leurs événements, lus page par page par l'API REST de Microsoft Graph. La connexion se fait uniquement avec Microsoft Entra ID (la connexion ci-dessous, à https://graph.microsoft.com/), gardée en mémoire pour cette session seulement, jamais dans le fichier.",
            ),
            Source::AtScale => l.t(
                "The cubes and perspectives of each catalog (project) of an AtScale XMLA endpoint, through the Analysis Services client. A cube loads once its dimensions and measures are chosen (Cube.Transform, in Transform data); the Navigator lists them but does not load them as they are. A user name and password or an API token is sent over HTTPS only and kept in memory for this session only, never in the file.",
                "Les cubes et perspectives de chaque catalogue (projet) d'un point de terminaison XMLA AtScale, par le client Analysis Services. Un cube se charge une fois ses dimensions et mesures choisies (Cube.Transform, dans Transformer les données) ; le Navigateur les liste mais ne les charge pas tels quels. Un nom d'utilisateur et un mot de passe ou un jeton d'API n'est envoyé qu'en HTTPS et n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::AnalysisServices => l.t(
                "The cubes and perspectives of each database of an Analysis Services server published over HTTP (the URL of msmdpump.dll), read over XML for Analysis. A cube loads once its dimensions and measures are chosen (Cube.Transform, in Transform data); the Navigator lists them but does not load them as they are. Azure Analysis Services, Power BI's XMLA endpoint, a server name and Windows sign-in are not supported. A password or token is sent over HTTPS only and kept in memory for this session only, never in the file.",
                "Les cubes et perspectives de chaque base d'un serveur Analysis Services publié par HTTP (l'URL de msmdpump.dll), lus par XML for Analysis. Un cube se charge une fois ses dimensions et mesures choisies (Cube.Transform, dans Transformer les données) ; le Navigateur les liste mais ne les charge pas tels quels. Azure Analysis Services, le point de terminaison XMLA de Power BI, un nom de serveur et la connexion Windows ne sont pas pris en charge. Un mot de passe ou un jeton n'est envoyé qu'en HTTPS et n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::Smartsheet => l.t(
                "The sheets and reports a Smartsheet account reaches, in the US or EU region, read through Smartsheet's REST API page by page, columns typed by their Smartsheet type. Power BI Desktop's OAuth sign-in to Smartsheet is not available: BIcraft uses an API access token you create in Smartsheet and paste here, kept in memory for this session only, never in the file.",
                "Les feuilles et rapports qu'un compte Smartsheet atteint, dans la région US ou EU, lus page par page par l'API REST de Smartsheet, les colonnes typées par leur type Smartsheet. La connexion OAuth de Power BI Desktop à Smartsheet n'est pas disponible : BIcraft utilise un jeton d'accès à l'API que vous créez dans Smartsheet et collez ici, gardé en mémoire pour cette session seulement, jamais dans le fichier.",
            ),
            Source::SynapseWorkspace => l.t(
                "The Azure Synapse Analytics workspaces your organizational account reaches in every subscription, listed by Azure Resource Manager: open a workspace, then its serverless pool (Built-in) or a dedicated SQL pool, then a database, to load its tables and views, read over TDS. A paused pool cannot be opened. Microsoft Entra ID only: one sign-in for Azure Resource Manager, one for the SQL pools under sql.azuresynapse.net; tokens are kept in memory for this session only, never in the file.",
                "Les espaces de travail Azure Synapse Analytics que votre compte professionnel atteint dans chaque abonnement, listés par Azure Resource Manager : ouvrez un espace de travail, puis son pool serverless (Built-in) ou un pool SQL dédié, puis une base de données, pour charger ses tables et vues, lues par TDS. Un pool en pause ne s'ouvre pas. Microsoft Entra ID seulement : une connexion pour Azure Resource Manager, une pour les pools SQL sous sql.azuresynapse.net ; les jetons ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier.",
            ),
            Source::DataVirtuality => l.t(
                "The tables and views of each schema of a Data Virtuality virtual database, through the PostgreSQL connector's client in its Data Virtuality mode. The connection is encrypted unless BICRAFT_POSTGRESQL_ENCRYPT says otherwise; the user name and password are kept in memory for this session only, never in the file; the port is 35433 unless given.",
                "Les tables et vues de chaque schéma d'une base virtuelle Data Virtuality, par le client du connecteur PostgreSQL dans son mode Data Virtuality. La connexion est chiffrée sauf si BICRAFT_POSTGRESQL_ENCRYPT dit autre chose ; le nom d'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier ; le port est 35433 sauf s'il est indiqué.",
            ),
            Source::Sdmx => l.t(
                "The observations of an SDMX data query, read as SDMX-CSV from the web service its URL names: one table, so no Navigator. Codes, labels or both, as the display format says; the labels in the language preference given, when the service has them. Anonymous access only; an SDMX-ML or SDMX-JSON answer is not read.",
                "Les observations d'une requête de données SDMX, lues en SDMX-CSV auprès du service web que nomme son URL : une seule table, donc pas de navigateur. Les codes, les libellés ou les deux, comme le dit le format d'affichage ; les libellés dans la langue de préférence indiquée, quand le service les a. Accès anonyme seulement ; une réponse SDMX-ML ou SDMX-JSON n'est pas lue.",
            ),
            Source::Cognite => l.t(
                "The tables of a Cognite Data Fusion project's OData service (assets, time series, events…) or of a data model's, read through the OData connector. Microsoft Entra ID only: the sign-in below; the token is kept in memory for this session only, never in the file. Cognite retires this connector on 2026-12-31: it serves existing reports, and custom OData queries are not supported.",
                "Les tables du service OData d'un projet Cognite Data Fusion (ressources, séries temporelles, événements…) ou d'un modèle de données, lues par le connecteur OData. Microsoft Entra ID seulement : la connexion ci-dessous ; le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier. Cognite retire ce connecteur le 31 décembre 2026 : il sert les rapports existants, et les requêtes OData personnalisées ne sont pas prises en charge.",
            ),
            Source::Datamarts => l.t(
                "The tables and views of a Power BI datamart, read over TDS from its endpoint: the endpoint's databases, then each one's tables. Microsoft Entra ID only: the sign-in below, for this endpoint; the token is kept in memory for this session only, never in the file. The tables are imported (no DirectQuery); without a server, the account's datamarts are not listed.",
                "Les tables et vues d'un datamart Power BI, lues par TDS à son point de terminaison : les bases de données du point de terminaison, puis les tables de chacune. Microsoft Entra ID seulement : la connexion ci-dessous, pour ce point de terminaison ; le jeton n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier. Les tables sont importées (pas de DirectQuery) ; sans serveur, les datamarts du compte ne sont pas listés.",
            ),
            Source::Odbc => l.t(
                "The tables and views of a database reached by an ODBC connection string, or the result of a SQL statement. BIcraft loads no ODBC driver: it reads through its own connector for the driver the string names (SQL Server, PostgreSQL, MySQL, MariaDB, Snowflake, ClickHouse, Databricks, Spark, Db2); a DSN or another driver is refused.",
                "Les tables et vues d'une base atteinte par une chaîne de connexion ODBC, ou le résultat d'une instruction SQL. BIcraft ne charge aucun pilote ODBC : il lit par son propre connecteur pour le pilote que nomme la chaîne (SQL Server, PostgreSQL, MySQL, MariaDB, Snowflake, ClickHouse, Databricks, Spark, Db2) ; un DSN ou un autre pilote est refusé.",
            ),
            Source::DynamicsNav => l.t(
                "The web services a company of a Dynamics NAV or Business Central on-premises server instance publishes, read through its OData V4 endpoint with a Basic credential (a user name and a password or web service access key). Windows sign-in is not supported.",
                "Les services web que publie une société d'une instance de serveur Dynamics NAV ou Business Central local, lus par son point de terminaison OData V4 avec des informations d'identification de base (un nom d'utilisateur et un mot de passe ou une clé d'accès au service web). La connexion Windows n'est pas prise en charge.",
            ),
            Source::PythonScript => l.t(
                "The data frames (pandas) a Python script leaves, each as a table. The script runs on this computer in your own Python interpreter, which needs pandas: BICRAFT_PYTHON_HOME, else the python the PATH finds. It runs only when you allow it, at Connect, at each preview and at Load.",
                "Les data frames (pandas) que laisse un script Python, chacun sous forme de table. Le script s'exécute sur cet ordinateur dans votre propre interpréteur Python, qui doit avoir pandas : BICRAFT_PYTHON_HOME, sinon le python que trouve le PATH. Il ne s'exécute que si vous l'autorisez, à la connexion, à chaque aperçu et au chargement.",
            ),
            Source::RScript => l.t(
                "The data frames an R script leaves, each as a table. The script runs on this computer in your own R interpreter: BICRAFT_R_HOME, else the Rscript the PATH finds. It runs only when you allow it, at Connect, at each preview and at Load.",
                "Les data frames que laisse un script R, chacun sous forme de table. Le script s'exécute sur cet ordinateur dans votre propre interpréteur R : BICRAFT_R_HOME, sinon le Rscript que trouve le PATH. Il ne s'exécute que si vous l'autorisez, à la connexion, à chaque aperçu et au chargement.",
            ),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Source::Folder => Icon::Folder,
            Source::Sql => Icon::Server,
            Source::Postgres
            | Source::MySql
            | Source::MariaDb
            | Source::SingleStore
            | Source::Db2
            | Source::Informix
            | Source::Hana
            | Source::Exasol
            | Source::Spark
            | Source::Impala
            | Source::HiveLlap
            | Source::AzureHiveLlap => Icon::Server,
            Source::AzureSql
            | Source::AzureSynapse
            | Source::AzureSqlMi
            | Source::AzurePostgres
            | Source::AzureMySql
            | Source::AzureHorizonDb
            | Source::Redshift
            | Source::Vertica
            | Source::ClickHouse
            | Source::Starburst => Icon::Server,
            Source::Snowflake
            | Source::Databricks
            | Source::BigQuery
            | Source::BigQueryEntra
            | Source::GoogleSheets
            | Source::GoogleAnalytics
            | Source::Kusto
            | Source::KqlDatabase
            | Source::Dataverse
            | Source::CosmosDb
            | Source::ResourceGraph
            | Source::DataverseLegacy
            | Source::BusinessCentral
            | Source::SalesforceObjects
            | Source::SalesforceReports => Icon::Server,
            Source::Web => Icon::Language,
            Source::OData => Icon::Link,
            Source::SharePointFolder
            | Source::Hdfs
            | Source::AzureBlob
            | Source::AzureDataLake
            | Source::AzureHdInsight => Icon::Folder,
            Source::AzureTable => Icon::Table,
            Source::Oracle
            | Source::Netezza
            | Source::StarburstEntra
            | Source::CosmosDbV2
            | Source::BusinessCentralOnPrem
            | Source::ActiveDirectory
            | Source::OleDb => Icon::Server,
            Source::AmazonS3 => Icon::Folder,
            Source::FabricSql
            | Source::FabricSqlAnalytics
            | Source::FabricWarehouse
            | Source::FabricLakehouse
            | Source::AmazonAthena
            | Source::DeltaSharing
            | Source::OpenSearch
            | Source::AmazonOpenSearch
            | Source::Elasticsearch
            | Source::Fhir
            | Source::Intune
            | Source::CostManagement
            | Source::AtScale
            | Source::AnalysisServices
            | Source::Smartsheet
            | Source::SynapseWorkspace
            | Source::Cognite
            | Source::Datamarts
            | Source::DataVirtuality => Icon::Server,
            Source::Sdmx => Icon::Language,
            Source::OutlookCalendar => Icon::Calendar,
            Source::OneLake => Icon::Folder,
            Source::Odbc | Source::DynamicsNav => Icon::Server,
            Source::PythonScript | Source::RScript => Icon::Edit,
            Source::Json
            | Source::Xml
            | Source::Parquet
            | Source::Pdf
            | Source::Html
            | Source::Access
            | Source::Sqlite
            | Source::DuckDb
            | Source::Zip => Icon::File,
            _ => Icon::Table,
        }
    }

    fn extensions(self) -> Option<&'static [&'static str]> {
        match self {
            Source::Excel => Some(&["xlsx", "xlsm", "xlsb", "xls", "ods"]),
            Source::Csv => Some(&["csv", "tsv", "txt", "prn", "tab", "dat", "asc", "gz"]),
            Source::Json => Some(&["json", "geojson", "jsonl", "ndjson", "gz"]),
            Source::Xml => Some(&["xml"]),
            Source::Parquet => Some(&["parquet"]),
            Source::Pdf => Some(&["pdf"]),
            Source::Html => Some(&["html", "htm", "xhtml"]),
            Source::Access => Some(&["accdb", "mdb"]),
            Source::Sqlite => Some(&["db", "sqlite", "sqlite3", "db3"]),
            Source::DuckDb => Some(&["duckdb", "db", "ddb"]),
            Source::Zip => Some(&["zip"]),
            Source::Folder
            | Source::Sql
            | Source::Postgres
            | Source::MySql
            | Source::MariaDb
            | Source::SingleStore
            | Source::Db2
            | Source::Informix
            | Source::Hana
            | Source::Exasol
            | Source::Spark
            | Source::Impala
            | Source::HiveLlap
            | Source::AzureHiveLlap
            | Source::AzureSql
            | Source::AzureSynapse
            | Source::AzureSqlMi
            | Source::AzurePostgres
            | Source::AzureMySql
            | Source::AzureHorizonDb
            | Source::Redshift
            | Source::Vertica
            | Source::ClickHouse
            | Source::Starburst
            | Source::Snowflake
            | Source::Databricks
            | Source::BigQuery
            | Source::BigQueryEntra
            | Source::GoogleSheets
            | Source::GoogleAnalytics
            | Source::Kusto
            | Source::KqlDatabase
            | Source::Dataverse
            | Source::AzureBlob
            | Source::AzureDataLake
            | Source::AzureTable
            | Source::AzureHdInsight
            | Source::CosmosDb
            | Source::ResourceGraph
            | Source::DataverseLegacy
            | Source::BusinessCentral
            | Source::SalesforceObjects
            | Source::SalesforceReports
            | Source::Web
            | Source::OData
            | Source::SharePointFolder
            | Source::SharePointList
            | Source::Hdfs
            | Source::Odbc
            | Source::DynamicsNav
            | Source::PythonScript
            | Source::RScript => None,
            Source::Oracle
            | Source::Netezza
            | Source::StarburstEntra
            | Source::CosmosDbV2
            | Source::BusinessCentralOnPrem
            | Source::ActiveDirectory
            | Source::AmazonS3
            | Source::OleDb
            | Source::FabricSql
            | Source::FabricSqlAnalytics
            | Source::FabricWarehouse
            | Source::FabricLakehouse
            | Source::OneLake
            | Source::AmazonAthena
            | Source::DeltaSharing
            | Source::OpenSearch
            | Source::AmazonOpenSearch
            | Source::Elasticsearch
            | Source::Fhir
            | Source::Intune
            | Source::CostManagement
            | Source::OutlookCalendar
            | Source::AtScale
            | Source::AnalysisServices
            | Source::Smartsheet
            | Source::SynapseWorkspace
            | Source::Sdmx
            | Source::Cognite
            | Source::Datamarts
            | Source::DataVirtuality => None,
        }
    }
}

/// One item of the Navigator.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub name: String,
    pub kind: String,
    pub m: String,
    pub hidden: bool,
    pub error: Option<String>,
    /// What `source.navigate` remarks on a text file's columns.
    pub warnings: Vec<Value>,
    /// What `source.navigate` says of the item once its marks for a missing value (`NA`, `-`) are blank.
    pub marks: Option<Marks>,
    /// A cube Navigator's item: the names reaching its view (`source.navigate`'s `view`).
    pub view: Option<Value>,
    /// A container (a Synapse workspace, pool or database, a Smartsheet workspace or folder): the
    /// `source.navigate` parameters that list what it holds. It loads nothing itself.
    pub open: Option<Value>,
}

/// The other query of an item whose columns of numbers hold marks for a missing value: the one that makes
/// them blank, or once chosen the one that keeps them as texts.
#[derive(Debug, Clone, PartialEq)]
pub struct Marks {
    pub m: String,
    pub warnings: Vec<Value>,
    /// The item's own query makes them blank.
    pub blank: bool,
}

impl Item {
    /// Takes the other query of [`Item::marks`].
    pub fn swap_marks(&mut self) {
        if let Some(other) = self.marks.as_mut() {
            std::mem::swap(&mut self.m, &mut other.m);
            std::mem::swap(&mut self.warnings, &mut other.warnings);
            other.blank = !other.blank;
        }
    }
}

/// A preview read once.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub columns: Vec<(String, String)>,
    pub rows: Vec<Vec<Value>>,
    pub truncated: bool,
    /// What the services left out of their answers, in the engine's words.
    pub cut: Vec<String>,
}

/// The Navigator: what `source.navigate` answered.
#[derive(Debug, Clone, PartialEq)]
pub struct Nav {
    pub path: String,
    pub data_root: String,
    pub items: Vec<Item>,
    pub checked: BTreeSet<usize>,
    pub selected: Option<usize>,
    pub preview: Option<Result<Preview, String>>,
    pub search: String,
    /// The connectors the source's queries need (`allow_connectors` of the answer).
    pub connectors: Vec<String>,
    /// The open folders of a hierarchical source's tree, by path ([`crate::nav_tree`]).
    pub expanded: BTreeSet<Vec<String>>,
    /// The `source.navigate` parameters of a cube Navigator (`kind`, `server`, `database`), which
    /// a cube item's fields are asked with; `null` for the other sources.
    pub cube_source: Value,
    /// The fields of the cube items opened, by item.
    pub cubes: BTreeMap<usize, crate::cube_tree::Cube>,
    /// A level was just opened (or left): the keyboard focus goes to its first item.
    pub focus_first: bool,
    /// Load makes a column of each field of the records the items hold (`source.load {expand_records}`).
    pub expand_records: bool,
}

/// A password typed in the dialog: never printed, emptied once sent.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(pub(crate) String);

impl Secret {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() {
            "Secret(empty)"
        } else {
            "Secret(…)"
        })
    }
}

/// A SQL Server database's connection, typed in the gallery.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SqlForm {
    pub server: String,
    pub database: String,
    /// A SQL statement (Desktop's advanced option); empty: the database's tables and views.
    pub query: String,
    /// A SQL Server login; empty: the session's credentials for the server, else the
    /// environment's.
    pub user: String,
    pub password: Secret,
    /// Spark's protocol, Hive LLAP's Thrift transport: Thrift over HTTP (`SparkProtocol.HTTP`)
    /// rather than TCP.
    pub http: bool,
    /// Spark's tables listed under their databases (`HierarchicalNavigation = true`).
    pub by_database: bool,
    /// Impala's anonymous access instead of a login.
    pub anonymous: bool,
    /// Exasol without encryption (`Exasol.Database(server, "No")`); off: encrypted, `"Yes"`.
    pub plain: bool,
    /// The file of the authority that signed the server's certificate ([`has_authority`]); empty: the
    /// system's authorities.
    pub ca_file: String,
}

/// A Snowflake account's, a Databricks warehouse's or an Azure Data Explorer cluster's connection,
/// typed in the gallery; the other cloud entries reuse its fields (Azure Cosmos DB: `server` the
/// account's URL, `database`, `token` the account key; Azure Resource Graph: `server` the query,
/// `role` the scope, `warehouse` the subscriptions, `database` the management groups).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloudForm {
    /// The account host (Snowflake), the workspace host (Databricks); unused for BigQuery or the cluster (Azure Data
    /// Explorer).
    pub server: String,
    /// The warehouse (Snowflake), the SQL warehouse's HTTP path (Databricks) or the billing
    /// project (BigQuery; empty: the first project listed); unused for Azure
    /// Data Explorer.
    pub warehouse: String,
    /// A role (Snowflake only); empty: the user's default. Azure Resource Graph's scope
    /// (`Tenant`, `Subscription`, `Management group`); empty: none given.
    pub role: String,
    /// One database (Snowflake), catalog (Databricks) or project (BigQuery) to list; empty: every one.
    pub database: String,
    /// An access token (an Azure Cosmos DB account's key); empty: the token entered before for
    /// this host, else the environment's.
    pub token: Secret,
    /// Azure Resource Graph: every page of the result (`resultTruncated = false`), not the first
    /// 1,000 records.
    pub all_records: bool,
    /// Databricks: whether large results may come through the workspace's cloud storage, once chosen
    /// ([`crate::large_results`]); `None`: as the engine does by default, or as chosen before.
    pub links: Option<bool>,
    /// What the switch shows while nobody touched it.
    pub links_now: bool,
}

/// How an Azure Storage account authenticates (`source.credentials {kind: azurestorage,
/// authentication}`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StorageAuth {
    /// The account key (Shared Key); empty: the credential the session already holds.
    #[default]
    Key,
    /// A Microsoft Entra access token; empty: the account's sign-in.
    Organizational,
    /// A shared access signature (SAS) token.
    Sas,
    Anonymous,
}

impl StorageAuth {
    pub const ALL: [StorageAuth; 4] = [
        StorageAuth::Key,
        StorageAuth::Organizational,
        StorageAuth::Sas,
        StorageAuth::Anonymous,
    ];

    /// The kinds a Get data entry offers (Microsoft Learn's connector pages: an account key for
    /// Table Storage, with Microsoft Entra sign-in; anonymous access or an account key for
    /// HDInsight (HDFS)).
    pub fn offered(source: Source) -> &'static [StorageAuth] {
        match source {
            Source::AzureTable => &[StorageAuth::Key, StorageAuth::Organizational],
            Source::AzureHdInsight => &[StorageAuth::Key, StorageAuth::Anonymous],
            _ => &Self::ALL,
        }
    }

    /// `source.credentials`' `authentication`.
    pub fn name(self) -> &'static str {
        match self {
            StorageAuth::Key => "key",
            StorageAuth::Organizational => "token",
            StorageAuth::Sas => "sas",
            StorageAuth::Anonymous => "anonymous",
        }
    }

    /// The kind of a credential `source.settings` lists (`key`, `token`, `organizational`,
    /// `sas`, `anonymous`); the account key when none is set.
    pub fn from_listed(c: Option<&str>) -> Self {
        match c {
            Some("token" | "organizational") => StorageAuth::Organizational,
            Some("sas") => StorageAuth::Sas,
            Some("anonymous") => StorageAuth::Anonymous,
            _ => StorageAuth::Key,
        }
    }

    pub fn text(self, l: Lang) -> &'static str {
        match self {
            StorageAuth::Key => l.t("Account key", "Clé de compte"),
            StorageAuth::Organizational => l.t("Organizational account", "Compte professionnel"),
            StorageAuth::Sas => l.t("Shared access signature (SAS)", "Signature d'accès partagé (SAS)"),
            StorageAuth::Anonymous => l.t("Anonymous", "Anonyme"),
        }
    }
}

/// An Azure Storage account's (Blob) or Data Lake folder's connection, typed in the gallery.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StorageForm {
    /// The account's name or URL (Blob), or the folder's URL (Data Lake).
    pub account: String,
    /// One container to list as a folder (Blob); empty: the account's containers.
    pub container: String,
    pub auth: StorageAuth,
    /// The account key or the access token typed; emptied once sent.
    pub secret: Secret,
}

/// An ODBC or OLE DB connection, a Dynamics NAV or Business Central (on-premises) server
/// instance, an Active Directory forest, Amazon S3 or a Python or R script, typed in the gallery.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OtherForm {
    /// ODBC's or OLE DB's connection string (its non-credential properties).
    pub connection_string: String,
    /// ODBC's or OLE DB's SQL statement; empty: the database's tables and views.
    pub query: String,
    /// Dynamics NAV's or Business Central's OData V4 URL, Active Directory's forest root domain,
    /// Amazon S3's bucket or folder URL (empty: the access key's buckets).
    pub url: String,
    pub company: String,
    /// A Basic credential: ODBC's database user, Dynamics NAV's user, Active Directory's user,
    /// Amazon S3's access key id; empty: the credential entered before, else the environment's.
    pub user: String,
    /// The password (Dynamics NAV's web service access key, Amazon S3's secret access key);
    /// emptied once sent.
    pub password: Secret,
    /// Amazon S3's session token (temporary credentials); emptied once sent.
    pub session_token: Secret,
    pub script: String,
    /// The user allows the script to run in their own interpreter (`allow_connectors`).
    pub allow_script: bool,
}

/// How an OpenSearch cluster signs in (`source.credentials {kind: opensearch, authentication}`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SearchAuth {
    /// Nothing is stored: the credential the session already holds for the server, else the
    /// environment's, else anonymous.
    #[default]
    Anonymous,
    /// A user name and a password.
    Basic,
    /// An AWS access key (Signature Version 4).
    Aws,
}

impl SearchAuth {
    pub const ALL: [SearchAuth; 3] = [SearchAuth::Anonymous, SearchAuth::Basic, SearchAuth::Aws];

    /// `source.credentials`' `authentication`.
    pub fn name(self) -> &'static str {
        match self {
            SearchAuth::Anonymous => "anonymous",
            SearchAuth::Basic => "basic",
            SearchAuth::Aws => "aws_sigv4",
        }
    }

    pub fn text(self, l: Lang) -> &'static str {
        match self {
            SearchAuth::Anonymous => l.t("Anonymous", "Anonyme"),
            SearchAuth::Basic => l.t("Basic", "De base"),
            SearchAuth::Aws => l.t("AWS access key", "Clé d'accès AWS"),
        }
    }
}

/// How an Analysis Services or AtScale endpoint signs in (`source.credentials {kind:
/// analysisservices | atscale, authentication}`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CubeAuth {
    /// A user name and a password (HTTP Basic); no user typed: nothing stored.
    #[default]
    Basic,
    /// An access token (AtScale: an API token); none typed: nothing stored.
    Token,
    /// Anonymous access (Analysis Services only).
    Anonymous,
}

impl CubeAuth {
    /// The kinds an entry offers: AtScale's endpoint takes a user name and password or an API token
    /// (docs/formats/xmla.md, *AtScale*), Analysis Services' also anonymous access.
    pub fn offered(source: Source) -> &'static [CubeAuth] {
        match source {
            Source::AtScale => &[CubeAuth::Basic, CubeAuth::Token],
            _ => &[CubeAuth::Basic, CubeAuth::Token, CubeAuth::Anonymous],
        }
    }

    pub fn text(self, source: Source, l: Lang) -> &'static str {
        match self {
            CubeAuth::Basic => l.t("User name and password", "Nom d'utilisateur et mot de passe"),
            CubeAuth::Token if source == Source::AtScale => l.t("API token", "Jeton d'API"),
            CubeAuth::Token => l.t("Access token", "Jeton d'accès"),
            CubeAuth::Anonymous => l.t("Anonymous", "Anonyme"),
        }
    }
}

/// A SQL database in Fabric or a SQL analytics endpoint, a OneLake folder, an Amazon Athena DSN,
/// a Delta Sharing server, an OpenSearch or Elasticsearch cluster, a FHIR server, an Azure Cost
/// Management scope, the Outlook calendars' options, an AtScale or Analysis Services endpoint or
/// a Smartsheet region, typed in the gallery.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServiceForm {
    /// A Fabric workspace's id.
    pub workspace: String,
    /// The SQL database's id (SQL database in Fabric), the lakehouse's or warehouse's name (SQL
    /// analytics endpoint).
    pub item: String,
    /// The SQL analytics endpoint is a warehouse's, not a lakehouse's (`artifact_type`).
    pub warehouse: bool,
    /// OneLake's path, Amazon Athena's DSN, the Delta Sharing server's URL, the OpenSearch server,
    /// the Elasticsearch cluster's URL, the FHIR server's base URL, the Intune Data Warehouse's
    /// feed URL, Azure Cost Management's scope value, the AtScale or Analysis Services endpoint's
    /// URL, SIS-CC SDMX's data query URL, Cognite's data source identifier, a datamart's server.
    pub location: String,
    /// One Delta Sharing share to list; empty: every share.
    pub share: String,
    /// Elasticsearch's column of document identifiers (`keyColumnName`); empty: none read.
    pub key_column: String,
    /// A FHIR search (`Patient?gender=female`); empty: every resource type the server searches.
    pub search_query: String,
    /// The Intune Data Warehouse's `maxHistoryDays` (1 to 7, 14 or 30); `None`: not sent.
    pub history_days: Option<u32>,
    /// The OpenSearch port; empty: 9200 (OpenSearch Project) or 443 (Amazon OpenSearch Service).
    pub port: String,
    /// OpenSearch over plain HTTP (`UseSSL = false`).
    pub plain: bool,
    pub auth: SearchAuth,
    /// OpenSearch's or Elasticsearch's Basic user; an AWS access key id (Amazon Athena,
    /// OpenSearch).
    pub user: String,
    /// The password, the secret access key, Delta Sharing's bearer token, OneLake's, FHIR's or
    /// the Intune Data Warehouse's access token, an AtScale or Analysis Services endpoint's password
    /// or token, Smartsheet's access token; emptied once sent.
    pub secret: Secret,
    /// An AWS session token (temporary credentials); emptied once sent.
    pub session_token: Secret,
    /// The AWS region an OpenSearch key signs for; empty: the one the host names.
    pub region: String,
    /// Google BigQuery (Microsoft Entra ID)'s audience URI (`BYOID_AudienceUri`); empty: the
    /// pool `powerquery-<tenant id>`.
    pub audience: String,
    /// `UseStorageApi = false` (Learn's default is true).
    pub no_storage_api: bool,
    /// BigQuery's connection and command timeouts, in seconds; empty: not sent.
    pub connection_timeout: String,
    pub command_timeout: String,
    /// The scope of BigQuery's and Starburst's sign-in: the Entra application the Google workforce
    /// pool or the Starburst coordinator trusts.
    pub scope: String,
    /// Azure Cost Management's scope is a path typed (`Manually Input Scope`), not an enrollment.
    pub cost_manual: bool,
    /// Azure Cost Management's number of months (0: the start and end dates).
    pub months: String,
    /// Azure Cost Management's start and end dates (`YYYY-MM-DD`); empty: not sent.
    pub start_date: String,
    pub end_date: String,
    /// Outlook Calendar: the flat Events collection (`HierarchicalNavigation = false`).
    pub flat: bool,
    /// Outlook Calendar: every column (`ColumnView = "All"`), not the Basic ones.
    pub all_columns: bool,
    /// An Analysis Services or AtScale endpoint's credential.
    pub cube_auth: CubeAuth,
    /// One Analysis Services database to list; empty: every database.
    pub database: String,
    /// Smartsheet's region is EU (`SmartsheetGlobal.Contents("EU")`); off: US.
    pub eu: bool,
    /// Cognite Data Fusion's CDF API URL (`environment`); empty: the connector's default.
    pub environment: String,
    /// SIS-CC SDMX's display format.
    pub display: SdmxDisplay,
    /// SIS-CC SDMX's label language preference (`"fr-CH, fr, en"`); empty: none sent.
    pub language: String,
}

/// SIS-CC SDMX's display format (`SDMX.Contents`' `option`, docs/formats/sdmx.md).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SdmxDisplay {
    #[default]
    CodesAndLabels,
    Codes,
    Labels,
}

impl SdmxDisplay {
    pub const ALL: [SdmxDisplay; 3] = [
        SdmxDisplay::CodesAndLabels,
        SdmxDisplay::Codes,
        SdmxDisplay::Labels,
    ];

    /// The value the call takes, one of Learn's three (written into the query as it is).
    pub fn name(self) -> &'static str {
        match self {
            SdmxDisplay::CodesAndLabels => "Show codes and labels",
            SdmxDisplay::Codes => "Show codes only",
            SdmxDisplay::Labels => "Show labels only",
        }
    }

    pub fn text(self, l: Lang) -> &'static str {
        match self {
            SdmxDisplay::CodesAndLabels => l.t("Show codes and labels", "Afficher les codes et les libellés"),
            SdmxDisplay::Codes => l.t("Show codes only", "Afficher les codes seulement"),
            SdmxDisplay::Labels => l.t("Show labels only", "Afficher les libellés seulement"),
        }
    }
}

/// The Microsoft Entra sign-in of the entries that take an organizational account's token
/// ([`Source::entra_sign_in`]): the form, then where the sign-in stands (never a token).
#[derive(Debug, Clone, PartialEq)]
pub struct EntraSignIn {
    /// The flow, the application registered in the tenant, the tenant, the authority, remember
    /// (Data source settings' Sign in… form; `row` unused).
    pub form: crate::source_settings::SignInForm,
    /// `source.sign_in`'s (kind, source), the row `source.settings` lists it in.
    pub key: Option<(String, String)>,
    pub state: Option<crate::source_settings::SignInRow>,
    /// The sign-in page to open in the system browser at the next frame, and the last opened.
    pub open_url: Option<String>,
    pub opened: Option<String>,
    /// The Fabric entries sign in to fabric.microsoft.com, which reads the items, rather than to
    /// api.fabric.microsoft.com, which lists them; the Synapse workspace entry to the SQL pools
    /// under sql.azuresynapse.net rather than to Azure Resource Manager, which lists them.
    pub fabric_sql: bool,
    /// A `source.sign_in` or `source.settings` of the sign-in is running.
    pub busy: bool,
    /// When `source.settings` was last asked (`egui` time).
    pub polled_at: f64,
}

impl Default for EntraSignIn {
    fn default() -> Self {
        Self {
            form: crate::source_settings::SignInForm {
                row: 0,
                device: false,
                client_id: String::new(),
                tenant: String::new(),
                authority: String::new(),
                redirect_port: String::new(),
                remember: true,
            },
            key: None,
            state: None,
            open_url: None,
            opened: None,
            fabric_sql: false,
            busy: false,
            polled_at: 0.0,
        }
    }
}

/// How a web source authenticates (`source.credentials {kind: web, authentication}`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WebMethod {
    /// Nothing is stored: the credential the session already holds for the URL, else anonymous.
    #[default]
    Anonymous,
    Basic,
    /// A Windows account, by NTLM.
    Windows,
    Key,
    Bearer,
}

impl WebMethod {
    pub const ALL: [WebMethod; 5] = [
        WebMethod::Anonymous,
        WebMethod::Basic,
        WebMethod::Windows,
        WebMethod::Key,
        WebMethod::Bearer,
    ];

    pub fn name(self) -> &'static str {
        match self {
            WebMethod::Anonymous => "anonymous",
            WebMethod::Basic => "basic",
            WebMethod::Windows => "windows",
            WebMethod::Key => "key",
            WebMethod::Bearer => "bearer",
        }
    }

    pub fn from_name(n: &str) -> Self {
        Self::ALL.into_iter().find(|m| m.name() == n).unwrap_or_default()
    }

    pub fn text(self, l: Lang) -> &'static str {
        match self {
            WebMethod::Anonymous => l.t("Anonymous", "Anonyme"),
            WebMethod::Basic => l.t("Basic", "De base"),
            WebMethod::Windows => l.t("Windows account", "Compte Windows"),
            WebMethod::Key => l.t("Web API key", "Clé d'API web"),
            WebMethod::Bearer => l.t(
                "Organizational account (access token)",
                "Compte professionnel (jeton d'accès)",
            ),
        }
    }
}

/// A web source's credential, typed in the dialog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebAuth {
    pub method: WebMethod,
    pub user: String,
    pub password: Secret,
    pub key: Secret,
    /// The header a key is sent in (empty: the query's ApiKeyName).
    pub header: String,
    pub token: Secret,
    /// The URL prefix the credential applies to; empty: the address typed.
    pub level: String,
}

impl WebAuth {
    /// `source.credentials`'s parameters for `url`, the secrets taken out of the form.
    pub fn take_params(&mut self, url: &str) -> Value {
        let level = if self.level.trim().is_empty() {
            url.to_string()
        } else {
            self.level.trim().to_string()
        };
        let mut p = json!({"kind": "web", "url": level, "authentication": self.method.name()});
        match self.method {
            WebMethod::Anonymous => {}
            WebMethod::Basic | WebMethod::Windows => {
                p["user"] = json!(self.user.trim());
                p["password"] = json!(std::mem::take(&mut self.password).0);
            }
            WebMethod::Key => {
                p["key"] = json!(std::mem::take(&mut self.key).0);
                if !self.header.trim().is_empty() {
                    p["header"] = json!(self.header.trim());
                }
            }
            WebMethod::Bearer => p["token"] = json!(std::mem::take(&mut self.token).0),
        }
        p
    }
}

/// The levels a credential may apply to: the URL's origin, then each longer path, up to the
/// URL itself (Desktop's "Select which level to apply these settings to").
pub fn levels(url: &str) -> Vec<String> {
    let url = url.trim();
    let path = url.split(['?', '#']).next().unwrap_or(url).trim_end_matches('/');
    let Some(i) = path.find("://") else {
        return Vec::new();
    };
    let start = i + 3;
    let mut out = Vec::new();
    let rest = path.get(start..).unwrap_or("");
    let host_end = rest.find('/').map_or(path.len(), |j| start + j);
    out.push(path.get(..host_end).unwrap_or(path).to_string());
    let mut at = host_end;
    while let Some(j) = path.get(at + 1..).and_then(|r| r.find('/')) {
        at = at + 1 + j;
        out.push(path.get(..at).unwrap_or(path).to_string());
    }
    if out.last().map(String::as_str) != Some(path) {
        out.push(path.to_string());
    }
    out.truncate(32);
    out
}

/// The open dialog's state (pure view state).
#[derive(Debug, Clone, PartialEq)]
pub struct GetData {
    pub source: Source,
    /// The user picked the source: a file is read as it says. Else as what the file is.
    pub picked: bool,
    /// What is looked for in the list of the sources.
    pub search: String,
    pub path: String,
    /// A text file's delimiter; empty: detected.
    pub delimiter: String,
    /// The culture a file writes its numbers and dates in; empty: the model's.
    pub culture: String,
    /// A text file's code page; empty: detected.
    pub encoding: String,
    /// The pages of a PDF file; empty: all.
    pub pages: String,
    pub sql: SqlForm,
    /// A Snowflake account or a Databricks warehouse.
    pub cloud: CloudForm,
    /// An Azure Storage account or Data Lake folder.
    pub storage: StorageForm,
    /// The address of a Web, OData or SharePoint source.
    pub url: String,
    /// The credential of a Web, OData or SharePoint source.
    pub auth: WebAuth,
    /// An ODBC connection, a Dynamics NAV server instance or a script.
    pub other: OtherForm,
    /// A Fabric item, a OneLake folder, an Amazon Athena DSN, a Delta Sharing server or an
    /// OpenSearch cluster.
    pub service: ServiceForm,
    /// The sign-in of the entries that take an organizational account's token.
    pub sign_in: EntraSignIn,
    pub nav: Option<Nav>,
    /// The levels of a Navigator that opens containers ([`Item::open`]): each the path shown and
    /// the `source.navigate` parameters that list it, the source's own first, the one shown last.
    pub levels: Vec<(String, Value)>,
    /// The levels to keep once the `source.navigate` running answers (none on an error).
    pub next_levels: Option<Vec<(String, Value)>>,
    /// The parameters of the `source.load` running.
    pub loading: Option<Value>,
    /// The first box of the source just picked takes the focus.
    pub focus: bool,
    /// A command of the dialog is running.
    pub busy: bool,
    pub problem: Option<String>,
    /// Bumped by every run: older answers are dropped.
    pub generation: u64,
}

/// What an answer of the dialog's commands is for ([`Then::GetData`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A SQL Server login stored; `source.navigate` follows.
    Credentials(u64),
    Navigate(u64),
    Preview(u64, usize),
    /// A cube item's fields and query (`source.navigate {view, fields}`): the item, the request's
    /// [`crate::cube_tree::Cube::seq`].
    Fields(u64, usize, u64),
    Load(u64),
    /// Edit data's read of the table (`crate::enter_data`).
    Read(u64),
    /// The grid's Load (`crate::enter_data`).
    Enter(u64),
    /// `source.sign_in`'s answer: the page to open, the sign-in's state.
    SignIn,
    /// `source.settings`' answer while a sign-in is pending: its state.
    SignInStatus,
}

/// Opens the gallery.
pub fn open(app: &mut App) {
    open_on(app, last_read(app));
}

/// The source read last, else the first.
fn last_read(app: &App) -> Source {
    Source::named(&app.prefs.data_source).unwrap_or(Source::Excel)
}

fn open_on(app: &mut App, source: Source) {
    app.cmd.get_data = Some(GetData {
        source,
        picked: false,
        search: String::new(),
        path: String::new(),
        delimiter: String::new(),
        pages: String::new(),
        culture: String::new(),
        encoding: String::new(),
        sql: SqlForm::default(),
        cloud: CloudForm::default(),
        storage: StorageForm::default(),
        url: String::new(),
        auth: WebAuth::default(),
        other: OtherForm::default(),
        service: ServiceForm::default(),
        sign_in: EntraSignIn::default(),
        nav: None,
        levels: Vec::new(),
        next_levels: None,
        loading: None,
        focus: false,
        busy: false,
        problem: None,
        generation: 0,
    });
}

/// Get data and Load open the dialog when run without their values (a ribbon or palette click);
/// the palette's Data source credentials without a server opens it on SQL Server database.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    let source = match id {
        NAVIGATE if params.get("path").is_none() && params.get("server").is_none() => last_read(app),
        LOAD if params.get("tables").is_none() => last_read(app),
        CREDENTIALS if params.get("server").is_none() && params.get("url").is_none() => Source::Sql,
        _ => return false,
    };
    open_on(app, source);
    true
}

/// Whether source `s` reads files named as `path` is.
fn reads(s: Source, path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    s.extensions()
        .is_some_and(|l| l.iter().any(|x| x.eq_ignore_ascii_case(ext)))
}

/// The file source that reads `path`, by its extension.
pub(crate) fn source_of(path: &Path) -> Option<Source> {
    Source::ALL.into_iter().find(|s| reads(*s, path))
}

/// A data file opened, or dropped on the window, as if it were a report: Get data on it when the
/// model open can take it, else what to do. False for a file that may be opened: a workbook
/// (its Power Pivot model), a `.json` (a model), and what no source reads.
pub fn opened(app: &mut App, path: &Path) -> bool {
    let Some(source) = source_of(path).filter(|s| !matches!(s, Source::Excel | Source::Json)) else {
        return false;
    };
    if app.loaded.is_some() && crate::ribbon::state(app, NAVIGATE).is_ok() {
        app.backstage = None;
        open_on(app, source);
        if let Some(d) = app.cmd.get_data.as_mut() {
            d.path = path.display().to_string();
        }
        connect(app);
        return true;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    app.error = Some(crate::tr!(
        app.lang,
        "{name} holds data, not a report. Create a blank report, then load it with Get data.",
        "{name} contient des données, pas un rapport. Créez un rapport vide, puis chargez-le avec Obtenir des données.",
        name = clip(&name, 120)
    ));
    true
}

/// A `.pbids` file was opened: Get data shows its source, as Desktop leads into the Navigator.
/// `source.navigate` on the file lists a local file or folder at once; a database or a URL comes
/// back as the form's values, filled in, for Connect to run with the credentials typed.
pub fn open_pbids(app: &mut App, path: &str) {
    open_on(app, Source::Excel);
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    d.path = path.to_string();
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    let g = d.generation;
    app.run(
        Call {
            id: NAVIGATE,
            params: json!({"path": path, "kind": "pbids"}),
        },
        Then::GetData(Step::Navigate(g)),
    );
}

/// A `.pbids` answer that names a network source: the form takes its values (nothing listed yet).
fn fill_from_pbids(d: &mut GetData, nav: &Value) {
    let kind = s(nav, "kind");
    let Some(source) = Source::ALL.into_iter().find(|x| x.kind() == kind) else {
        return;
    };
    d.source = source;
    if source.is_database() {
        d.sql.server = s(nav, "server");
        d.sql.database = s(nav, "database");
        d.sql.query = s(nav, "query");
    } else {
        d.url = s(nav, "url");
    }
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// Keeps the source that was just read: Get data opens on it next.
fn remember(app: &mut App, step: &Step, r: &Result<Value, String>) {
    let (Some(d), Step::Navigate(g), Ok(v)) = (&app.cmd.get_data, step, r) else {
        return;
    };
    let read = d.source.text(Lang::En);
    let connections = v.get("kind").and_then(Value::as_str) == Some("pbids");
    if *g == d.generation && !connections && app.prefs.data_source != read {
        app.prefs.data_source = read.to_string();
        app.save_prefs();
    }
}

/// The answer of one of the dialog's commands.
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    if matches!(step, Step::Read(_) | Step::Enter(_)) {
        crate::enter_data::answer(app, step, r);
        return;
    }
    remember(app, &step, &r);
    let l = app.lang;
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    match step {
        Step::SignIn => {
            d.sign_in.busy = false;
            match r {
                Ok(v) => {
                    d.sign_in.key = Some((s(&v, "kind"), s(&v, "source")));
                    d.sign_in.state = Some(sign_in_row(&v));
                    if let Some(u) = v.get("authorize_url").and_then(Value::as_str) {
                        d.sign_in.open_url = Some(u.to_string());
                        d.sign_in.opened = Some(u.to_string());
                    }
                }
                Err(e) => {
                    d.sign_in.state = None;
                    d.problem = Some(clip(&e, 600));
                }
            }
        }
        Step::SignInStatus => {
            d.sign_in.busy = false;
            let Ok(v) = r else { return };
            let Some((kind, source)) = d.sign_in.key.clone() else {
                return;
            };
            let found = v
                .get("sources")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|x| s(x, "kind") == kind && (s(x, "key") == source || s(x, "source") == source))
                .and_then(|x| x.get("sign_in"))
                .filter(|x| x.is_object());
            if let Some(si) = found {
                d.sign_in.state = Some(sign_in_row(si));
            }
        }
        Step::Credentials(g) if g == d.generation => match r {
            Ok(_) => navigate(app),
            Err(e) => {
                d.busy = false;
                d.problem = Some(clip(&e, 600));
            }
        },
        Step::Navigate(g) if g == d.generation => {
            d.busy = false;
            match r {
                // a .pbids file naming a database or a URL: its values go into the form
                Ok(v) if v.get("kind").and_then(Value::as_str) == Some("pbids") => {
                    fill_from_pbids(d, v.get("navigate").unwrap_or(&Value::Null));
                    d.problem = None;
                }
                Ok(v) => {
                    // a container opens as the next level: a Synapse entry's own parameters, a
                    // Smartsheet workspace's or folder's ids under the region
                    let open = |i: &Value| match i.get("navigate") {
                        Some(p) if p.is_object() => Some(p.clone()),
                        _ => i
                            .get("within")
                            .filter(|w| w.is_array())
                            .map(|w| json!({"kind": s(&v, "kind"), "region": s(&v, "region"), "within": w})),
                    };
                    let items: Vec<Item> = v
                        .get("items")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .take(MAX_LISTED)
                        .map(|i| Item {
                            name: s(i, "name"),
                            kind: s(i, "kind"),
                            m: s(i, "m"),
                            hidden: i.get("hidden").and_then(Value::as_bool).unwrap_or(false),
                            error: i.get("error").and_then(Value::as_str).map(str::to_string),
                            warnings: i
                                .get("warnings")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default(),
                            marks: i.get("blank_marks").map(|b| Marks {
                                m: s(b, "m"),
                                warnings: b
                                    .get("warnings")
                                    .and_then(Value::as_array)
                                    .cloned()
                                    .unwrap_or_default(),
                                blank: false,
                            }),
                            view: i.get("view").filter(|v| v.is_object()).cloned(),
                            open: open(i),
                        })
                        .collect();
                    // a cube Navigator: what its items' fields are asked with
                    let cube_source = if items.iter().any(|i| i.view.is_some()) {
                        let mut p = json!({"kind": s(&v, "kind"), "server": s(&v, "server")});
                        if !s(&v, "database").is_empty() {
                            p["database"] = json!(s(&v, "database"));
                        }
                        p
                    } else {
                        Value::Null
                    };
                    // a source of one item comes checked and shown, as Desktop's text files
                    let one = items.len() == 1
                        && items
                            .first()
                            .is_some_and(|i| i.error.is_none() && i.open.is_none());
                    // the source of a .pbids file: its gallery entry shows
                    if v.get("pbids").is_some()
                        && let Some(src) = Source::ALL.into_iter().find(|x| x.kind() == s(&v, "kind"))
                    {
                        d.source = src;
                    }
                    let path = match (v.get("server"), v.get("url"), v.get("account")) {
                        (Some(_), _, _) if s(&v, "database").is_empty() => s(&v, "server"),
                        (Some(_), _, _) => format!("{} › {}", s(&v, "server"), s(&v, "database")),
                        (None, Some(_), _) => s(&v, "url"),
                        (None, None, Some(_)) if s(&v, "container").is_empty() => s(&v, "account"),
                        (None, None, Some(_)) => format!("{} › {}", s(&v, "account"), s(&v, "container")),
                        // a source that names no server (Azure Resource Graph)
                        _ if v.get("source").is_some() => s(&v, "source"),
                        _ if v.get("connection_string").is_some() => s(&v, "connection_string"),
                        // an Active Directory forest
                        _ if v.get("domain").is_some() => s(&v, "domain"),
                        // an Amazon Athena DSN; a Fabric workspace's item
                        _ if v.get("dsn").is_some() => s(&v, "dsn"),
                        // Fabric.Warehouse()'s or Lakehouse.Contents()'s workspaces, then one's items
                        _ if matches!(s(&v, "kind").as_str(), "fabric_warehouse" | "fabric_lakehouse") => {
                            let source = match s(&v, "kind").as_str() {
                                "fabric_warehouse" => Source::FabricWarehouse,
                                _ => Source::FabricLakehouse,
                            };
                            let names = [source.text(l).to_string(), s(&v, "workspace"), s(&v, "database")];
                            let names: Vec<String> = names.into_iter().filter(|n| !n.is_empty()).collect();
                            names.join(" › ")
                        }
                        _ if v.get("workspace").is_some() => {
                            format!("{} › {}", s(&v, "workspace"), s(&v, "database"))
                        }
                        // Synapse.Contents()'s workspaces
                        _ if s(&v, "kind") == "synapse_workspace" => {
                            Source::SynapseWorkspace.text(l).to_string()
                        }
                        // a Cognite project's (or data model's) service
                        _ if s(&v, "kind") == "cognite" => s(&v, "project"),
                        _ => s(&v, "path"),
                    };
                    // a level opened from a container (or left for the one above): the path that
                    // reached it, and the focus on its first item
                    let mut focus_first = false;
                    if let Some(levels) = d.next_levels.take() {
                        focus_first = levels.len() > 1 || d.levels.len() > 1;
                        d.levels = levels;
                    }
                    let path = match d.levels.last() {
                        Some((shown, _)) if d.levels.len() > 1 => shown.clone(),
                        _ => path,
                    };
                    let connectors = v
                        .get("allow_connectors")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    d.nav = Some(Nav {
                        path,
                        connectors,
                        data_root: s(&v, "data_root"),
                        checked: if one { BTreeSet::from([0]) } else { BTreeSet::new() },
                        selected: None,
                        items,
                        preview: None,
                        search: String::new(),
                        expanded: BTreeSet::new(),
                        cube_source,
                        cubes: BTreeMap::new(),
                        focus_first,
                        expand_records: false,
                    });
                    d.problem = None;
                    if one {
                        select(app, 0);
                    }
                }
                Err(e) => {
                    d.next_levels = None;
                    d.problem = Some(clip(&e, 600));
                }
            }
        }
        Step::Preview(g, i) if g == d.generation => {
            if let Some(n) = d.nav.as_mut()
                && n.selected == Some(i)
            {
                n.preview = Some(r.map(|v| preview_of(&v, PREVIEW_ROWS)));
            }
        }
        Step::Fields(g, i, seq) if g == d.generation => {
            let Some(n) = d.nav.as_mut() else { return };
            let Some(c) = n.cubes.get_mut(&i).filter(|c| c.seq == seq) else {
                return;
            };
            match r {
                Ok(v) => {
                    c.fields = Some(Ok(crate::cube_tree::Fields::of(&v)));
                    let error = v.get("error").and_then(Value::as_str).map(str::to_string);
                    let loadable = error.is_none();
                    if let Some(it) = n.items.get_mut(i) {
                        it.m = s(&v, "m");
                        it.error = error;
                    }
                    // a view of chosen fields is ticked for Load and previewed; none: not loadable
                    if loadable {
                        n.checked.insert(i);
                    } else {
                        n.checked.remove(&i);
                    }
                    if n.selected == Some(i) {
                        select(app, i);
                    }
                }
                Err(e) => {
                    let e = clip(&e, 600);
                    if c.fields.is_none() {
                        c.fields = Some(Err(e.clone()));
                    }
                    if n.selected == Some(i) {
                        n.preview = Some(Err(e));
                    }
                }
            }
        }
        Step::Load(g) if g == d.generation => {
            d.busy = false;
            match r {
                Ok(v) => {
                    let from = d.loading.take().unwrap_or(Value::Null);
                    app.cmd.get_data = None;
                    let said = left_out(&v, app.lang).or_else(|| related(&v, app.lang));
                    let tables = from
                        .get("tables")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|t| s(t, "name"))
                        .collect();
                    let said = said.unwrap_or_default();
                    if !crate::data_load::read(app, tables, &from, said.clone()) && !said.is_empty() {
                        app.status = said;
                    }
                }
                Err(e) => {
                    let e = Err(e);
                    if !crate::large_results::refused(app, LOAD, &e)
                        && let Err(e) = e
                    {
                        problem(app, &e);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Shows `error` in the dialog, when it is open.
pub fn problem(app: &mut App, error: &str) {
    if let Some(d) = app.cmd.get_data.as_mut() {
        d.problem = Some(clip(&crate::engine_words::said(app.lang, error), 600));
    }
}

/// What the answer `v` of `source.load` says of the relationships it found and added with the
/// tables; `None` when there is none.
fn related(v: &Value, l: Lang) -> Option<String> {
    let n = v
        .pointer("/autodetected/added")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    (n > 0).then(|| {
        crate::trn!(
            l,
            n,
            [
                "Loaded, with {n} relationship found between the tables",
                "Loaded, with {n} relationships found between the tables"
            ],
            [
                "Chargé, avec {n} relation trouvée entre les tables",
                "Chargé, avec {n} relations trouvées entre les tables"
            ]
        )
    })
}

/// What the answer `v` of `source.load` says of the columns no model holds (binary, nested), left
/// out of the tables loaded; `None` when there is none.
fn left_out(v: &Value, l: Lang) -> Option<String> {
    let tables = v.get("tables").and_then(Value::as_array)?;
    let names: Vec<&str> = tables
        .iter()
        .filter_map(|t| t.get("left_out").and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if names.is_empty() {
        return None;
    }
    let names = clip(&names.join(", "), 300);
    Some(crate::tr!(
        l,
        "Loaded without the columns a model cannot hold: {names}",
        "Chargé sans les colonnes qu'un modèle ne peut pas contenir : {names}",
        names
    ))
}

/// A sign-in as `source.sign_in` or `source.settings` gives it (never a token).
fn sign_in_row(v: &Value) -> crate::source_settings::SignInRow {
    let opt = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    crate::source_settings::SignInRow {
        state: s(v, "state"),
        account: opt("account"),
        user_code: opt("user_code"),
        verification_uri: opt("verification_uri"),
        error: opt("error"),
    }
}

/// Sign in with Microsoft Entra ID: `source.sign_in {kind: fhir, url}` for the FHIR server typed,
/// `{kind: bigquery, scope}` for Google BigQuery (Microsoft Entra ID), `{kind: web | odata, url}`
/// for the Intune feed, the OData feed, the Common Data Service environment, Business
/// Central's API and Microsoft Graph (Outlook Calendar), `{kind: sqlserver, server}` for a
/// Dataverse environment and Fabric's two hosts, `{kind: kusto, server}` for the cluster typed,
/// `{kind: resourcegraph}` for Azure Resource Graph and Azure Cost Management, `{kind:
/// azurestorage, account}` for the storage account typed and OneLake's, `{kind: starburst,
/// server, scope}` for a Starburst server secured by Entra ID and `{kind: analysisservices,
/// server}` for the endpoint typed (each with the scope the engine gives it, but Starburst's,
/// which has none), with the form's settings (the empty ones left to the environment).
fn sign_in(app: &mut App) {
    let l = app.lang;
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    let f = &d.service;
    let location = f.location.trim();
    let lower = location.to_ascii_lowercase();
    let mut p = match d.source {
        Source::Fhir if lower.starts_with("http://") || lower.starts_with("https://") => {
            json!({"kind": "fhir", "url": location})
        }
        Source::Fhir => {
            d.problem = Some(
                l.t(
                    "Type the FHIR server's base URL, which starts with http:// or https://.",
                    "Saisissez l'URL de base du serveur FHIR, qui commence par http:// ou https://.",
                )
                .into(),
            );
            return;
        }
        Source::BigQueryEntra if !f.scope.trim().is_empty() => {
            json!({"kind": "bigquery", "scope": f.scope.trim()})
        }
        Source::BigQueryEntra => {
            d.problem = Some(
                l.t(
                    "Type the scope of the Microsoft Entra application your Google workforce pool trusts.",
                    "Saisissez l'étendue de l'application Microsoft Entra à laquelle votre pool d'identités de personnel Google fait confiance.",
                )
                .into(),
            );
            return;
        }
        Source::Intune | Source::OData | Source::DataverseLegacy => {
            let url = match d.source {
                Source::OData => d.url.trim(),
                Source::DataverseLegacy => d.cloud.server.trim(),
                _ => location,
            };
            let lower = url.to_ascii_lowercase();
            if !(lower.starts_with("http://") || lower.starts_with("https://")) {
                d.problem = Some(
                    l.t(
                        "Type an address that starts with http:// or https://.",
                        "Saisissez une adresse qui commence par http:// ou https://.",
                    )
                    .into(),
                );
                return;
            }
            let kind = if d.source == Source::OData { "odata" } else { "web" };
            json!({"kind": kind, "url": url})
        }
        Source::BusinessCentral => json!({"kind": "web", "url": BUSINESS_CENTRAL_API}),
        Source::Dataverse if !d.cloud.server.trim().is_empty() => {
            json!({"kind": "sqlserver", "server": d.cloud.server.trim()})
        }
        Source::FabricWarehouse
        | Source::FabricLakehouse
        | Source::FabricSql
        | Source::FabricSqlAnalytics => {
            let server = if d.sign_in.fabric_sql {
                FABRIC_SQL_HOST
            } else {
                FABRIC_API_HOST
            };
            json!({"kind": "sqlserver", "server": server})
        }
        Source::Kusto | Source::KqlDatabase if !d.cloud.server.trim().is_empty() => {
            json!({"kind": "kusto", "server": d.cloud.server.trim()})
        }
        // one sign-in to Azure Resource Manager, which both read with
        Source::ResourceGraph | Source::CostManagement => json!({"kind": "resourcegraph"}),
        Source::AzureBlob | Source::AzureDataLake | Source::AzureTable
            if !d.storage.account.trim().is_empty() =>
        {
            json!({"kind": "azurestorage", "account": d.storage.account.trim()})
        }
        Source::OneLake => json!({"kind": "azurestorage", "account": ONELAKE_ACCOUNT}),
        Source::StarburstEntra if !d.sql.server.trim().is_empty() && !f.scope.trim().is_empty() => {
            json!({"kind": "starburst", "server": d.sql.server.trim(), "scope": f.scope.trim()})
        }
        Source::StarburstEntra => {
            d.problem = Some(
                l.t(
                    "Type the server and the scope of the coordinator's Microsoft Entra application.",
                    "Saisissez le serveur et l'étendue de l'application Microsoft Entra du coordinateur.",
                )
                .into(),
            );
            return;
        }
        Source::AnalysisServices if lower.starts_with("http://") || lower.starts_with("https://") => {
            json!({"kind": "analysisservices", "server": location})
        }
        Source::AnalysisServices => {
            d.problem = Some(
                l.t(
                    "Type the URL of the server's msmdpump.dll, which starts with https://.",
                    "Saisissez l'URL du fichier msmdpump.dll du serveur, qui commence par https://.",
                )
                .into(),
            );
            return;
        }
        Source::OutlookCalendar => json!({"kind": "odata", "url": MICROSOFT_GRAPH}),
        // Azure Resource Manager lists the workspaces and pools; one sign-in under
        // sql.azuresynapse.net serves every workspace's SQL endpoints
        Source::SynapseWorkspace if d.sign_in.fabric_sql => {
            json!({"kind": "sqlserver", "server": SYNAPSE_SQL_DOMAIN})
        }
        Source::SynapseWorkspace => json!({"kind": "resourcegraph"}),
        // the host that serves the project's OData service: a data model URL typed as the
        // identifier, else the CDF API URL, else the connector's default; one sign-in per host
        Source::Cognite => {
            let environment = f.environment.trim();
            let url = if lower.starts_with("http://") || lower.starts_with("https://") {
                location
            } else if environment.is_empty() {
                COGNITE_API
            } else {
                environment
            };
            let lower = url.to_ascii_lowercase();
            let Some(origin) = levels(url)
                .into_iter()
                .next()
                .filter(|_| lower.starts_with("http://") || lower.starts_with("https://"))
            else {
                d.problem = Some(
                    l.t(
                        "Type a CDF API URL that starts with https://, or leave it empty.",
                        "Saisissez une URL d'API CDF qui commence par https://, ou laissez-la vide.",
                    )
                    .into(),
                );
                return;
            };
            json!({"kind": "odata", "url": origin})
        }
        Source::Datamarts if !location.is_empty() => {
            json!({"kind": "sqlserver", "server": location})
        }
        _ => return,
    };
    let form = &d.sign_in.form;
    p["flow"] = json!(if form.device { "device" } else { "browser" });
    p["remember"] = json!(form.remember);
    for (k, v) in [
        ("client_id", &form.client_id),
        ("tenant", &form.tenant),
        ("authority", &form.authority),
    ] {
        if !v.trim().is_empty() {
            p[k] = json!(v.trim());
        }
    }
    d.problem = None;
    d.sign_in.busy = true;
    d.sign_in.state = None;
    d.sign_in.key = None;
    app.run(
        Call {
            id: crate::source_settings::SIGN_IN,
            params: p,
        },
        Then::GetData(Step::SignIn),
    );
}

/// While the sign-in is pending, `source.settings` follows it (once a second).
fn follow_sign_in(app: &mut App, now: f64) {
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    let pending = d.sign_in.state.as_ref().is_some_and(|s| s.state == "pending");
    if !pending || d.sign_in.busy || now - d.sign_in.polled_at < SIGN_IN_POLL_SECS {
        return;
    }
    d.sign_in.polled_at = now;
    d.sign_in.busy = true;
    app.run(
        Call {
            id: crate::source_settings::LIST,
            params: json!({}),
        },
        Then::GetData(Step::SignInStatus),
    );
}

/// A `query.preview` answer, its first `max` rows.
pub fn preview_of(v: &Value, max: usize) -> Preview {
    let columns = v
        .get("columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| (s(c, "name"), s(c, "data_type")))
        .collect();
    let rows = v
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(max)
        .map(|r| r.as_array().cloned().unwrap_or_default())
        .collect();
    Preview {
        columns,
        rows,
        truncated: v.get("truncated").and_then(Value::as_bool).unwrap_or(false),
        cut: (v.get("cut").and_then(Value::as_array).into_iter().flatten())
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
    }
}

/// Says what the services left out of the rows of `p`.
pub(crate) fn cut_notes(ui: &mut egui::Ui, p: &Preview, l: Lang, color: egui::Color32) {
    for said in &p.cut {
        let text = format!("⚠ {}", clip(&crate::engine_words::said(l, said), 600));
        let r = ui.label(RichText::new(&text).color(color));
        crate::keyboard::live_region(ui.ctx(), r.id, &text);
    }
}

/// Connect: `source.navigate` on the path typed or picked.
pub fn connect(app: &mut App) {
    let detect = !app.prefs.no_type_detection;
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    if d.source.is_database() {
        connect_sql(app);
        return;
    }
    if d.source.is_cloud() {
        connect_cloud(app);
        return;
    }
    if d.source.is_url() {
        connect_url(app);
        return;
    }
    if d.source.is_storage() {
        connect_storage(app);
        return;
    }
    if d.source.is_other() {
        connect_other(app);
        return;
    }
    if d.source.is_service() {
        connect_service(app);
        return;
    }
    let path = d.path.trim().to_string();
    // a file that is not of the source the gallery opened on (or no workbook under Excel workbook) is read
    // as what it is (a source picked may be given any name: JSON kept in a .txt)
    if (d.source == Source::Excel || !d.picked)
        && let Some(s) = source_of(Path::new(&path))
    {
        d.source = s;
    }
    if path.is_empty() {
        d.problem = Some(
            app.lang
                .t(
                    "Type or pick the path of the source.",
                    "Saisissez ou choisissez le chemin de la source.",
                )
                .into(),
        );
        return;
    }
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    d.problem = None;
    let mut p = json!({"path": path, "kind": d.source.kind()});
    if d.source.is_text_files() {
        let given = [("culture", &d.culture), ("encoding", &d.encoding)];
        for (key, value) in given {
            if !value.is_empty() {
                p[key] = json!(value);
            }
        }
    }
    if d.source == Source::Csv && !d.delimiter.is_empty() {
        p["delimiter"] = json!(d.delimiter);
    }
    if d.source == Source::Pdf && !d.pages.trim().is_empty() {
        p["pages"] = json!(d.pages.trim());
    }
    // File › Options and settings › Data load: type detection off
    if !detect {
        p["detect_types"] = json!(false);
    }
    let g = d.generation;
    app.run(
        Call {
            id: NAVIGATE,
            params: p,
        },
        Then::GetData(Step::Navigate(g)),
    );
}

/// Connect on a Web or OData source: `source.navigate {kind, url}`.
fn connect_url(app: &mut App) {
    let l = app.lang;
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    let url = d.url.trim().to_string();
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        d.problem = Some(
            l.t(
                "Type an address that starts with http:// or https://.",
                "Saisissez une adresse qui commence par http:// ou https://.",
            )
            .into(),
        );
        return;
    }
    if d.auth.method == WebMethod::Anonymous {
        navigate(app);
        return;
    }
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    d.problem = None;
    let g = d.generation;
    let p = d.auth.take_params(&url);
    app.run(
        Call {
            id: CREDENTIALS,
            params: p,
        },
        Then::GetData(Step::Credentials(g)),
    );
}

/// Connect on an Azure Storage account or Data Lake folder: `source.credentials {kind:
/// azurestorage}` when a key, token or shared access signature is typed (the field is emptied at
/// once) or anonymous access is chosen, then `source.navigate`.
fn connect_storage(app: &mut App) {
    let l = app.lang;
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    let account = d.storage.account.trim().to_string();
    if account.is_empty() {
        d.problem = Some(if d.source == Source::AzureDataLake {
            l.t("Type the folder's URL.", "Saisissez l'URL du dossier.")
                .into()
        } else {
            l.t(
                "Type the account's name or URL.",
                "Saisissez le nom ou l'URL du compte.",
            )
            .into()
        });
        return;
    }
    // nothing typed: the credential the session holds, the sign-in or the environment's
    if d.storage.auth != StorageAuth::Anonymous && d.storage.secret.is_empty() {
        navigate(app);
        return;
    }
    let f = &mut d.storage;
    let params = storage_credentials(&account, f.auth, &mut f.secret);
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    d.problem = None;
    let g = d.generation;
    app.run(
        Call {
            id: CREDENTIALS,
            params,
        },
        Then::GetData(Step::Credentials(g)),
    );
}

/// The `source.credentials {kind: azurestorage}` params of `auth` with the secret typed, which
/// is taken out of the form.
pub(crate) fn storage_credentials(account: &str, auth: StorageAuth, secret: &mut Secret) -> Value {
    let mut params = json!({"kind": "azurestorage", "account": account, "authentication": auth.name()});
    let field = match auth {
        StorageAuth::Anonymous => return params,
        StorageAuth::Key => "key",
        StorageAuth::Organizational | StorageAuth::Sas => "token",
    };
    params[field] = json!(std::mem::take(secret).0.trim());
    params
}

/// Connect on an ODBC or OLE DB connection, a Dynamics NAV or Business Central (on-premises)
/// server instance, an Active Directory forest, Amazon S3 or a script: `source.credentials` when a
/// user name (Amazon S3: an access key id) is typed (ODBC's `{kind: odbc}`, kept as the mapped
/// connector's sign-in; the server instance's Basic credential for the URL; `{kind:
/// activedirectory}`, `{kind: amazons3}`; the secret fields are emptied at once), then
/// `source.navigate`. OLE DB takes no credential here: the mapped connector's sign-in. A script
/// runs only once the user allows it.
fn connect_other(app: &mut App) {
    let l = app.lang;
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    let f = &d.other;
    let url = f.url.trim().to_ascii_lowercase();
    let problem = match d.source {
        Source::Odbc | Source::OleDb if f.connection_string.trim().is_empty() => {
            Some(l.t("Type the connection string.", "Saisissez la chaîne de connexion."))
        }
        s if s.is_nav() && !(url.starts_with("http://") || url.starts_with("https://")) => Some(l.t(
            "Type the OData URL, which starts with http:// or https://.",
            "Saisissez l'URL OData, qui commence par http:// ou https://.",
        )),
        s if s.is_nav() && f.company.trim().is_empty() => {
            Some(l.t("Type the company.", "Saisissez la société."))
        }
        Source::ActiveDirectory if url.is_empty() => Some(l.t("Type the domain.", "Saisissez le domaine.")),
        s if s.is_script() && f.script.trim().is_empty() => {
            Some(l.t("Type the script.", "Saisissez le script."))
        }
        s if s.is_script() && !f.allow_script => Some(l.t(
            "Allow the script to run in your own interpreter first.",
            "Autorisez d'abord l'exécution du script dans votre propre interpréteur.",
        )),
        _ => None,
    };
    if let Some(p) = problem {
        d.problem = Some(p.into());
        return;
    }
    let user = f.user.trim().to_string();
    if d.source.is_script() || d.source == Source::OleDb || user.is_empty() {
        navigate(app);
        return;
    }
    let password = std::mem::take(&mut d.other.password).0;
    let session_token = std::mem::take(&mut d.other.session_token).0;
    let f = &d.other;
    let params = match d.source {
        Source::Odbc => {
            json!({"kind": "odbc", "connection_string": f.connection_string.trim(), "user": user, "password": password})
        }
        Source::ActiveDirectory => {
            json!({"kind": "activedirectory", "domain": f.url.trim(), "user": user, "password": password})
        }
        Source::AmazonS3 => {
            let mut p =
                json!({"kind": "amazons3", "access_key_id": user, "secret_access_key": password.trim()});
            if !f.url.trim().is_empty() {
                p["url"] = json!(f.url.trim());
            }
            if !session_token.trim().is_empty() {
                p["session_token"] = json!(session_token.trim());
            }
            p
        }
        _ => {
            json!({"kind": "web", "url": f.url.trim(), "authentication": "basic", "user": user, "password": password})
        }
    };
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    d.problem = None;
    let g = d.generation;
    app.run(
        Call {
            id: CREDENTIALS,
            params,
        },
        Then::GetData(Step::Credentials(g)),
    );
}

/// Connect on a Fabric item, a OneLake folder, an Amazon Athena DSN, a Delta Sharing server, an
/// OpenSearch or Elasticsearch cluster, a FHIR server or the Intune Data Warehouse: `source.credentials` when a secret is
/// typed (OneLake's token as the Azure Storage account `onelake`'s, `{kind: amazonathena, dsn}`,
/// `{kind: deltasharing, url}`, `{kind: opensearch, server, authentication}`, `{kind:
/// elasticsearch, url, authentication: basic}`, `{kind: fhir, url, token}`, the Intune Data
/// Warehouse's `{kind: web, url, authentication: organizational, token}`; the secret fields are
/// emptied at once), then `source.navigate`. A Fabric item takes no credential here: the
/// Microsoft Entra sign-in.
fn connect_service(app: &mut App) {
    let l = app.lang;
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    let f = &d.service;
    let location = f.location.trim().to_string();
    let lower = location.to_ascii_lowercase();
    let port_ok = f.port.trim().is_empty() || f.port.trim().parse::<u16>().is_ok_and(|p| p > 0);
    let problem = match d.source {
        Source::FabricSql | Source::FabricSqlAnalytics
            if f.workspace.trim().is_empty() || f.item.trim().is_empty() =>
        {
            Some(if d.source == Source::FabricSql {
                l.t(
                    "Type the workspace ID and the SQL database ID.",
                    "Saisissez l'ID de l'espace de travail et l'ID de la base de données SQL.",
                )
            } else {
                l.t(
                    "Type the workspace ID and the item's name.",
                    "Saisissez l'ID de l'espace de travail et le nom de l'élément.",
                )
            })
        }
        Source::OneLake if !location.starts_with('/') => Some(l.t(
            "Type the OneLake path, which starts with /: /<workspace>/<item>[/<folder>…].",
            "Saisissez le chemin OneLake, qui commence par / : /<espace de travail>/<élément>[/<dossier>…].",
        )),
        Source::AmazonAthena if location.is_empty() => Some(l.t(
            "Type the data source name (DSN).",
            "Saisissez le nom de source de données (DSN).",
        )),
        Source::DeltaSharing if !(lower.starts_with("http://") || lower.starts_with("https://")) => {
            Some(l.t(
                "Type the sharing server's URL, which starts with http:// or https://.",
                "Saisissez l'URL du serveur de partage, qui commence par http:// ou https://.",
            ))
        }
        Source::Elasticsearch if !(lower.starts_with("http://") || lower.starts_with("https://")) => {
            Some(l.t(
                "Type the cluster's URL, which starts with http:// or https://.",
                "Saisissez l'URL du cluster, qui commence par http:// ou https://.",
            ))
        }
        Source::Fhir if !(lower.starts_with("http://") || lower.starts_with("https://")) => Some(l.t(
            "Type the FHIR server's base URL, which starts with http:// or https://.",
            "Saisissez l'URL de base du serveur FHIR, qui commence par http:// ou https://.",
        )),
        Source::Intune if !(lower.starts_with("http://") || lower.starts_with("https://")) => Some(l.t(
            "Type the feed URL the Intune admin center gives, which starts with https://.",
            "Saisissez l'URL du flux que donne le centre d'administration Intune, qui commence par https://.",
        )),
        Source::BigQueryEntra if location.is_empty() => Some(l.t(
            "Type the billing project ID.",
            "Saisissez l'ID du projet de facturation.",
        )),
        Source::BigQueryEntra
            if [&f.connection_timeout, &f.command_timeout]
                .iter()
                .any(|t| !t.trim().is_empty() && timeout_secs(t).is_none()) =>
        {
            Some(l.t(
                "Type each timeout as whole seconds from 1 to 86400, or leave it empty.",
                "Saisissez chaque délai en secondes entières de 1 à 86400, ou laissez-le vide.",
            ))
        }
        Source::OpenSearch | Source::AmazonOpenSearch if location.is_empty() => {
            Some(l.t("Type the server.", "Saisissez le serveur."))
        }
        Source::OpenSearch | Source::AmazonOpenSearch if !port_ok => Some(l.t(
            "Type a port from 1 to 65535, or leave it empty.",
            "Saisissez un port de 1 à 65535, ou laissez-le vide.",
        )),
        Source::CostManagement if location.is_empty() => Some(l.t(
            "Type the scope value: the enrollment number, or the billing account's or profile's path.",
            "Saisissez la valeur de l'étendue : le numéro d'inscription, ou le chemin du compte ou du profil de facturation.",
        )),
        Source::CostManagement if cost_months(&f.months).is_none() => Some(l.t(
            "Type the number of months, a whole number from 0 to 120 (0: the start and end dates).",
            "Saisissez le nombre de mois, un nombre entier de 0 à 120 (0 : les dates de début et de fin).",
        )),
        Source::AtScale | Source::AnalysisServices
            if !(lower.starts_with("http://") || lower.starts_with("https://")) =>
        {
            Some(l.t(
                "Type the endpoint's URL, which starts with https://.",
                "Saisissez l'URL du point de terminaison, qui commence par https://.",
            ))
        }
        Source::Sdmx if !(lower.starts_with("http://") || lower.starts_with("https://")) => Some(l.t(
            "Type the data query URL, which starts with http:// or https://.",
            "Saisissez l'URL de la requête de données, qui commence par http:// ou https://.",
        )),
        _ => None,
    };
    if let Some(p) = problem {
        d.problem = Some(p.into());
        return;
    }
    let f = &mut d.service;
    let params = match d.source {
        Source::OneLake if !f.secret.is_empty() => {
            let token = std::mem::take(&mut f.secret).0;
            Some(
                json!({"kind": "azurestorage", "account": "onelake", "authentication": "token", "token": token.trim()}),
            )
        }
        Source::AmazonAthena if !f.user.trim().is_empty() => {
            let secret = std::mem::take(&mut f.secret).0;
            let session = std::mem::take(&mut f.session_token).0;
            let mut p = json!({"kind": "amazonathena", "dsn": location, "access_key_id": f.user.trim(), "secret_access_key": secret.trim()});
            if !session.trim().is_empty() {
                p["session_token"] = json!(session.trim());
            }
            Some(p)
        }
        Source::DeltaSharing if !f.secret.is_empty() => {
            let token = std::mem::take(&mut f.secret).0;
            Some(json!({"kind": "deltasharing", "url": location, "token": token.trim()}))
        }
        Source::Elasticsearch if f.auth == SearchAuth::Basic && !f.user.trim().is_empty() => {
            let password = std::mem::take(&mut f.secret).0;
            Some(
                json!({"kind": "elasticsearch", "url": location, "authentication": "basic", "user": f.user.trim(), "password": password}),
            )
        }
        Source::Fhir if !f.secret.is_empty() => {
            let token = std::mem::take(&mut f.secret).0;
            Some(
                json!({"kind": "fhir", "url": location, "authentication": "organizational", "token": token.trim()}),
            )
        }
        // the Entra token of the one source GoogleBigQueryAad
        Source::BigQueryEntra if !f.secret.is_empty() => {
            let token = std::mem::take(&mut f.secret).0;
            Some(json!({"kind": "bigquery", "server": "GoogleBigQueryAad", "token": token.trim()}))
        }
        // the feed's organizational account, a web source's bearer token for its URL
        Source::Intune if !f.secret.is_empty() => {
            let token = std::mem::take(&mut f.secret).0;
            Some(
                json!({"kind": "web", "url": location, "authentication": "organizational", "token": token.trim()}),
            )
        }
        Source::OpenSearch | Source::AmazonOpenSearch
            if f.auth == SearchAuth::Basic && !f.user.trim().is_empty() =>
        {
            let password = std::mem::take(&mut f.secret).0;
            Some(
                json!({"kind": "opensearch", "server": location, "authentication": "basic", "user": f.user.trim(), "password": password}),
            )
        }
        Source::OpenSearch | Source::AmazonOpenSearch
            if f.auth == SearchAuth::Aws && !f.user.trim().is_empty() =>
        {
            let secret = std::mem::take(&mut f.secret).0;
            let session = std::mem::take(&mut f.session_token).0;
            let mut p = json!({"kind": "opensearch", "server": location, "authentication": "aws_sigv4", "access_key_id": f.user.trim(), "secret_access_key": secret.trim()});
            if !session.trim().is_empty() {
                p["session_token"] = json!(session.trim());
            }
            if !f.region.trim().is_empty() {
                p["region"] = json!(f.region.trim());
            }
            Some(p)
        }
        // an AtScale or Analysis Services endpoint: a user name and password, a token, or anonymous
        // access (Analysis Services)
        Source::AtScale | Source::AnalysisServices => {
            let kind = d.source.kind();
            match f.cube_auth {
                CubeAuth::Basic if !f.user.trim().is_empty() => {
                    let password = std::mem::take(&mut f.secret).0;
                    Some(
                        json!({"kind": kind, "server": location, "authentication": "basic", "user": f.user.trim(), "password": password}),
                    )
                }
                CubeAuth::Token if !f.secret.is_empty() => {
                    let token = std::mem::take(&mut f.secret).0;
                    Some(
                        json!({"kind": kind, "server": location, "authentication": "token", "token": token.trim()}),
                    )
                }
                CubeAuth::Anonymous if d.source == Source::AnalysisServices => {
                    Some(json!({"kind": kind, "server": location, "authentication": "anonymous"}))
                }
                _ => None,
            }
        }
        // the one token of every SmartsheetGlobal.Contents call
        Source::Smartsheet if !f.secret.is_empty() => {
            let token = std::mem::take(&mut f.secret).0;
            Some(json!({"kind": "smartsheet", "token": token.trim()}))
        }
        // nothing typed (or a Fabric item): the credential the session holds, the sign-in or the
        // environment's
        _ => None,
    };
    let Some(params) = params else {
        navigate(app);
        return;
    };
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    d.problem = None;
    let g = d.generation;
    app.run(
        Call {
            id: CREDENTIALS,
            params,
        },
        Then::GetData(Step::Credentials(g)),
    );
}

/// Azure Cost Management's number of months typed: a whole number from 0 to 120.
fn cost_months(text: &str) -> Option<u32> {
    text.trim().parse::<u32>().ok().filter(|n| *n <= 120)
}

/// A BigQuery timeout typed: whole seconds from 1 to 86400.
fn timeout_secs(text: &str) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|n| (1..=86_400).contains(n))
}

/// Connect on a SQL Server, PostgreSQL, MySQL, Db2, Informix or SAP HANA database: `source.credentials` when a login is typed
/// (the password field is emptied at once), then `source.navigate`.
fn connect_sql(app: &mut App) {
    let l = app.lang;
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    let server = d.sql.server.trim().to_string();
    if server.is_empty() {
        d.problem = Some(l.t("Type the server.", "Saisissez le serveur.").into());
        return;
    }
    if d.source.takes_database() && !d.source.database_optional() && d.sql.database.trim().is_empty() {
        d.problem = Some(
            l.t(
                "Type the server and the database.",
                "Saisissez le serveur et la base de données.",
            )
            .into(),
        );
        return;
    }
    let anonymous = d.source == Source::Impala && d.sql.anonymous;
    // Starburst secured by Entra ID: the access token typed (in the password field), else the
    // server's sign-in
    let entra = d.source == Source::StarburstEntra;
    let user = d.sql.user.trim().to_string();
    if (entra && d.sql.password.is_empty()) || (!entra && user.is_empty() && !anonymous) {
        navigate(app);
        return;
    }
    let password = std::mem::take(&mut d.sql.password).0;
    let ca_file = d.sql.ca_file.trim().to_string();
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    d.problem = None;
    let g = d.generation;
    let kind = d.source.credential_kind();
    let params = if anonymous {
        json!({"kind": kind, "server": server, "authentication": "anonymous"})
    } else if entra {
        json!({"kind": kind, "server": server, "authentication": "token", "token": password.trim()})
    } else {
        let mut p = json!({"kind": kind, "server": server, "user": user, "password": password});
        if has_authority(kind) && !ca_file.is_empty() {
            p["ca_file"] = json!(ca_file);
        }
        p
    };
    app.run(
        Call {
            id: CREDENTIALS,
            params,
        },
        Then::GetData(Step::Credentials(g)),
    );
}

/// Connect on a Snowflake account, a Databricks warehouse or an Azure Data Explorer cluster:
/// `source.credentials` when a token is typed (the field is emptied at once), then
/// `source.navigate`.
fn connect_cloud(app: &mut App) {
    let l = app.lang;
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    // BigQuery's projects, Google Analytics' property and Salesforce's login URL are optional
    let bigquery =
        d.source == Source::BigQuery || d.source == Source::GoogleAnalytics || d.source.is_salesforce();
    let server = d.cloud.server.trim().to_string();
    let kusto = matches!(d.source, Source::Kusto | Source::KqlDatabase);
    // a URL and a token, no warehouse
    let sheets = d.source == Source::GoogleSheets;
    // Azure Cosmos DB's URL and Azure Resource Graph's query: no warehouse either
    let cosmos = matches!(d.source, Source::CosmosDb | Source::CosmosDbV2);
    let graph = d.source == Source::ResourceGraph;
    // Microsoft Entra sign-in only: no token typed here
    let signed_in = matches!(
        d.source,
        Source::Dataverse | Source::DataverseLegacy | Source::BusinessCentral
    );
    let no_warehouse = kusto || sheets || cosmos || graph || signed_in;
    if !bigquery && (server.is_empty() || (!no_warehouse && d.cloud.warehouse.trim().is_empty())) {
        d.problem = Some(
            if cosmos {
                l.t("Type the account's URL.", "Saisissez l'URL du compte.")
            } else if graph {
                l.t("Type the query.", "Saisissez la requête.")
            } else if sheets {
                l.t(
                    "Type the spreadsheet's URL.",
                    "Saisissez l'URL de la feuille de calcul.",
                )
            } else if d.source == Source::Dataverse {
                l.t(
                    "Type the environment's domain.",
                    "Saisissez le domaine de l'environnement.",
                )
            } else if d.source == Source::DataverseLegacy {
                l.t(
                    "Type the environment's URL.",
                    "Saisissez l'URL de l'environnement.",
                )
            } else if d.source == Source::BusinessCentral {
                l.t("Type the environment.", "Saisissez l'environnement.")
            } else if kusto {
                l.t("Type the cluster.", "Saisissez le cluster.")
            } else if d.source == Source::Snowflake {
                l.t(
                    "Type the server and the warehouse.",
                    "Saisissez le serveur et l'entrepôt.",
                )
            } else {
                l.t(
                    "Type the server hostname and the HTTP path.",
                    "Saisissez le nom d'hôte du serveur et le chemin HTTP.",
                )
            }
            .into(),
        );
        return;
    }
    let links = d.cloud.links.filter(|_| d.source == Source::Databricks);
    if (d.cloud.token.is_empty() && links.is_none()) || signed_in {
        navigate(app);
        return;
    }
    if let Some(on) = links {
        d.cloud.links_now = on;
        d.cloud.links = None;
        app.cmd.workspace_links.insert(server.to_lowercase(), on);
    }
    let token = std::mem::take(&mut d.cloud.token).0;
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    d.problem = None;
    let g = d.generation;
    // (a KQL database signs in as a cluster does)
    let kind = match d.source {
        Source::KqlDatabase => Source::Kusto.kind(),
        s => s.kind(),
    };
    let params = if d.source.is_salesforce() {
        let mut p = json!({"kind": kind, "token": token.trim()});
        if !server.is_empty() {
            p["url"] = json!(server);
        }
        p
    } else if cosmos {
        // the v2 function signs in with the same account key
        json!({"kind": "cosmosdb", "url": server, "key": token.trim()})
    } else if bigquery || sheets || graph {
        json!({"kind": kind, "token": token.trim()})
    } else {
        let mut p = json!({"kind": kind, "server": server});
        if !token.trim().is_empty() {
            p["token"] = json!(token.trim());
        }
        if let Some(on) = links {
            p["external_links"] = json!(on);
        }
        p
    };
    app.run(
        Call {
            id: CREDENTIALS,
            params,
        },
        Then::GetData(Step::Credentials(g)),
    );
}

/// `source.navigate` on the database, the cloud warehouse or the address typed.
fn navigate(app: &mut App) {
    let detect = !app.prefs.no_type_detection;
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    d.problem = None;
    let p = if d.source == Source::BigQuery {
        let c = &d.cloud;
        let mut p = json!({"kind": "bigquery"});
        if !c.database.trim().is_empty() {
            p["project"] = json!(c.database.trim());
        }
        if !c.warehouse.trim().is_empty() {
            p["billing_project"] = json!(c.warehouse.trim());
        }
        p
    } else if d.source == Source::GoogleAnalytics {
        // the property, then the API names of its dimensions and measures, comma-separated
        let c = &d.cloud;
        let mut p = json!({"kind": "googleanalytics"});
        if !c.server.trim().is_empty() {
            p["property"] = json!(c.server.trim());
        }
        let names = |s: &str| -> Vec<String> {
            s.split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(String::from)
                .collect()
        };
        for (key, text) in [("dimensions", &c.warehouse), ("measures", &c.database)] {
            let list = names(text);
            if !list.is_empty() {
                p[key] = json!(list);
            }
        }
        p
    } else if d.source.is_salesforce() {
        let c = &d.cloud;
        let mut p = json!({"kind": "salesforce", "reports": d.source == Source::SalesforceReports});
        if !c.server.trim().is_empty() {
            p["url"] = json!(c.server.trim());
        }
        if !c.warehouse.trim().is_empty() {
            p["api_version"] = json!(c.warehouse.trim());
        }
        p
    } else if d.source == Source::CosmosDb {
        let c = &d.cloud;
        let mut p = json!({"kind": "cosmosdb", "url": c.server.trim()});
        if !c.database.trim().is_empty() {
            p["database"] = json!(c.database.trim());
        }
        p
    } else if d.source == Source::CosmosDbV2 {
        json!({"kind": d.source.kind(), "url": d.cloud.server.trim()})
    } else if d.source == Source::ResourceGraph {
        // the query, then the scope and its ids as AzureResourceGraph.Query takes them
        let c = &d.cloud;
        let mut p = json!({"kind": "resourcegraph", "query": c.server.trim()});
        for (key, text) in [
            ("scope", &c.role),
            ("subscriptions", &c.warehouse),
            ("management_groups", &c.database),
        ] {
            if !text.trim().is_empty() {
                p[key] = json!(text.trim());
            }
        }
        if c.all_records {
            p["result_truncated"] = json!(false);
        }
        p
    } else if d.source == Source::DataverseLegacy || d.source == Source::GoogleSheets {
        json!({"kind": d.source.kind(), "url": d.cloud.server.trim()})
    } else if d.source == Source::BusinessCentral {
        let c = &d.cloud;
        let mut p = json!({"kind": d.source.kind(), "environment": c.server.trim()});
        if !c.database.trim().is_empty() {
            p["company"] = json!(c.database.trim());
        }
        p
    } else if d.source.is_cloud() {
        let c = &d.cloud;
        let mut p = json!({"kind": d.source.kind(), "server": c.server.trim()});
        if d.source == Source::Snowflake {
            p["warehouse"] = json!(c.warehouse.trim());
            if !c.role.trim().is_empty() {
                p["role"] = json!(c.role.trim());
            }
        } else if d.source == Source::Databricks {
            p["http_path"] = json!(c.warehouse.trim());
        }
        if !c.database.trim().is_empty() && d.source != Source::Dataverse {
            p["database"] = json!(c.database.trim());
        }
        p
    } else if d.source.is_storage() {
        let f = &d.storage;
        let mut p = json!({"kind": "azurestorage"});
        if d.source == Source::AzureDataLake {
            p["url"] = json!(f.account.trim());
        } else {
            p["account"] = json!(f.account.trim());
            if d.source != Source::AzureTable && !f.container.trim().is_empty() {
                p["container"] = json!(f.container.trim());
            }
            match d.source {
                Source::AzureTable => p["service"] = json!("table"),
                Source::AzureHdInsight => p["service"] = json!("hdinsight"),
                _ => {}
            }
        }
        if !detect {
            p["detect_types"] = json!(false);
        }
        p
    } else if d.source.is_service() {
        let f = &d.service;
        let location = f.location.trim();
        match d.source {
            // the workspaces; a workspace's items, then an item's tables open from the Navigator
            Source::FabricWarehouse => json!({"kind": "fabric_warehouse"}),
            Source::FabricLakehouse => json!({"kind": "fabric_lakehouse"}),
            Source::FabricSql => {
                json!({"kind": "fabric_sql", "workspace": f.workspace.trim(), "database": f.item.trim()})
            }
            Source::FabricSqlAnalytics => json!({
                "kind": "fabric_sql_analytics",
                "workspace": f.workspace.trim(),
                "database": f.item.trim(),
                "artifact_type": if f.warehouse { "Warehouse" } else { "Lakehouse" },
            }),
            Source::OneLake => {
                let mut p = json!({"kind": "onelake", "path": location});
                if !detect {
                    p["detect_types"] = json!(false);
                }
                p
            }
            Source::AmazonAthena => json!({"kind": "amazonathena", "dsn": location}),
            Source::DeltaSharing => {
                let mut p = json!({"kind": "deltasharing", "url": location});
                if !f.share.trim().is_empty() {
                    p["share"] = json!(f.share.trim());
                }
                p
            }
            Source::Elasticsearch => {
                let mut p = json!({"kind": "elasticsearch", "url": location});
                if !f.key_column.trim().is_empty() {
                    p["key_column"] = json!(f.key_column.trim());
                }
                p
            }
            Source::Fhir => {
                let mut p = json!({"kind": "fhir", "url": location});
                if !f.search_query.trim().is_empty() {
                    p["search_query"] = json!(f.search_query.trim());
                }
                p
            }
            Source::Intune => {
                let mut p = json!({"kind": "intune", "url": location});
                if let Some(days) = f.history_days {
                    p["max_history_days"] = json!(days);
                }
                p
            }
            Source::BigQueryEntra => {
                let mut p = json!({"kind": "bigquery_entra", "billing_project": location});
                if !f.audience.trim().is_empty() {
                    p["audience"] = json!(f.audience.trim());
                }
                if f.no_storage_api {
                    p["use_storage_api"] = json!(false);
                }
                for (k, t) in [
                    ("connection_timeout", &f.connection_timeout),
                    ("command_timeout", &f.command_timeout),
                ] {
                    if let Some(n) = timeout_secs(t) {
                        p[k] = json!(n);
                    }
                }
                p
            }
            Source::CostManagement => {
                let scope = if f.cost_manual {
                    "Manually Input Scope"
                } else {
                    "Enrollment Number"
                };
                let mut p = json!({
                    "kind": "costmanagement",
                    "scope": scope,
                    "scope_value": location,
                    "months": cost_months(&f.months).unwrap_or(0),
                });
                for (k, t) in [("start_date", &f.start_date), ("end_date", &f.end_date)] {
                    if !t.trim().is_empty() {
                        p[k] = json!(t.trim());
                    }
                }
                p
            }
            Source::OutlookCalendar => json!({
                "kind": "outlook_calendar",
                "hierarchical": !f.flat,
                "column_view": if f.all_columns { "All" } else { "Basic" },
            }),
            Source::AtScale => json!({"kind": "atscale", "server": location}),
            Source::Smartsheet => {
                json!({"kind": "smartsheet", "region": if f.eu { "EU" } else { "US" }})
            }
            // the workspaces; each level below opens from the Navigator
            Source::SynapseWorkspace => json!({"kind": "synapse_workspace"}),
            // the call is the table: one item, checked and previewed at once
            Source::Sdmx => {
                let mut p = json!({"kind": "sdmx", "url": location, "option": f.display.name()});
                if !f.language.trim().is_empty() {
                    p["language"] = json!(f.language.trim());
                }
                p
            }
            Source::Cognite => {
                let mut p = json!({"kind": "cognite", "project": location});
                if !f.environment.trim().is_empty() {
                    p["environment"] = json!(f.environment.trim());
                }
                p
            }
            Source::Datamarts => json!({"kind": "datamarts", "server": location}),
            Source::AnalysisServices => {
                let mut p = json!({"kind": "analysisservices", "server": location});
                if !f.database.trim().is_empty() {
                    p["database"] = json!(f.database.trim());
                }
                p
            }
            search => {
                let mut p = json!({"kind": search.kind(), "server": location, "use_ssl": !f.plain});
                if let Ok(port) = f.port.trim().parse::<u16>() {
                    p["port"] = json!(port);
                }
                p
            }
        }
    } else if d.source.is_other() {
        let f = &d.other;
        match d.source {
            Source::Odbc => {
                let mut p = json!({"kind": "odbc", "connection_string": f.connection_string.trim()});
                if !f.query.trim().is_empty() {
                    p["query"] = json!(f.query.trim());
                }
                p
            }
            Source::OleDb => {
                let mut p = json!({"kind": "oledb", "connection_string": f.connection_string.trim()});
                if !f.query.trim().is_empty() {
                    p["query"] = json!(f.query.trim());
                }
                p
            }
            s if s.is_nav() => {
                json!({"kind": s.kind(), "url": f.url.trim(), "company": f.company.trim()})
            }
            Source::ActiveDirectory => json!({"kind": "activedirectory", "domain": f.url.trim()}),
            Source::AmazonS3 => {
                let mut p = json!({"kind": "amazons3"});
                if !f.url.trim().is_empty() {
                    p["url"] = json!(f.url.trim());
                }
                p
            }
            script => {
                let mut p = json!({"kind": script.kind(), "script": f.script});
                // the user's allowance, else the engine refuses to run it
                if f.allow_script {
                    p["allow_connectors"] = json!([script.kind()]);
                }
                p
            }
        }
    } else if d.source.is_url() {
        let mut p = json!({"kind": d.source.kind(), "url": d.url.trim()});
        // File › Options and settings › Data load: type detection off
        if !detect && d.source.kind() == "web" {
            p["detect_types"] = json!(false);
        }
        p
    } else {
        let mut p = json!({"kind": d.source.kind(), "server": d.sql.server.trim()});
        if d.source.takes_database() && !(d.source.database_optional() && d.sql.database.trim().is_empty()) {
            // Starburst's field is its catalog
            let key = if d.source.is_starburst() {
                "catalog"
            } else {
                "database"
            };
            p[key] = json!(d.sql.database.trim());
        }
        if d.source.takes_statement() && !d.sql.query.trim().is_empty() {
            p["query"] = json!(d.sql.query.trim());
        }
        if matches!(d.source, Source::Spark | Source::HiveLlap) {
            p["protocol"] = json!(if d.sql.http { "http" } else { "standard" });
        }
        if d.source == Source::Spark && d.sql.by_database {
            p["hierarchical"] = json!(true);
        }
        if d.source == Source::Exasol {
            p["encrypted"] = json!(!d.sql.plain);
        }
        p
    };
    // the source's own level: a container opened from it goes on top
    d.next_levels = Some(vec![(String::new(), p.clone())]);
    let g = d.generation;
    app.run(
        Call {
            id: NAVIGATE,
            params: p,
        },
        Then::GetData(Step::Navigate(g)),
    );
}

/// Opens container item `i` ([`Item::open`]): `source.navigate` with its parameters lists what
/// it holds as the Navigator's next level.
fn open_level(app: &mut App, i: usize) {
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    let Some((path, p)) = d.nav.as_ref().and_then(|n| {
        n.items
            .get(i)
            .map(|it| (format!("{} › {}", n.path, it.name), it.open.clone()))
    }) else {
        return;
    };
    let Some(p) = p else { return };
    let mut levels = d.levels.clone();
    levels.push((path, p.clone()));
    list_level(app, levels, p);
}

/// Up one level: the level above the one shown, listed again.
fn up_level(app: &mut App) {
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    if d.levels.len() < 2 {
        return;
    }
    let mut levels = d.levels.clone();
    levels.pop();
    let Some((_, p)) = levels.last().cloned() else {
        return;
    };
    list_level(app, levels, p);
}

/// Runs `source.navigate {p}`; `levels` become the Navigator's once it answers.
fn list_level(app: &mut App, levels: Vec<(String, Value)>, p: Value) {
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    d.problem = None;
    d.next_levels = Some(levels);
    let g = d.generation;
    app.run(
        Call {
            id: NAVIGATE,
            params: p,
        },
        Then::GetData(Step::Navigate(g)),
    );
}

/// The parameters a source's queries run with: its data root, the connectors it needs.
fn source_params(p: &mut Value, n: &Nav) {
    if !n.data_root.is_empty() || n.connectors.is_empty() {
        p["data_root"] = json!(n.data_root);
    }
    if !n.connectors.is_empty() {
        p["allow_connectors"] = json!(n.connectors);
    }
}

/// Shows item `i`: its preview (`query.preview` on its query).
pub fn select(app: &mut App, i: usize) {
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    let g = d.generation;
    let Some(n) = d.nav.as_mut() else { return };
    let Some(item) = n.items.get(i) else { return };
    // a container opens rather than previews
    if item.open.is_some() {
        open_level(app, i);
        return;
    }
    n.selected = Some(i);
    // a cube item opened the first time: its fields
    if item.view.is_some() && !n.cubes.contains_key(&i) {
        n.cubes.insert(i, crate::cube_tree::Cube::default());
        cube_fields(app, i);
        let Some(n) = app.cmd.get_data.as_mut().and_then(|d| d.nav.as_mut()) else {
            return;
        };
        if let Some(e) = n.items.get(i).and_then(|it| it.error.clone()) {
            n.preview = Some(Err(e));
        }
        return;
    }
    if let Some(e) = &item.error {
        n.preview = Some(Err(e.clone()));
        return;
    }
    n.preview = None;
    let mut p = json!({"expression": item.m, "limit": PREVIEW_ROWS});
    source_params(&mut p, n);
    app.run(
        Call {
            id: "query.preview",
            params: p,
        },
        Then::GetData(Step::Preview(g, i)),
    );
}

/// Asks for the fields of cube item `i` and the query of the fields chosen in it
/// (`source.navigate {kind, server, database?, view, fields}`).
fn cube_fields(app: &mut App, i: usize) {
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    let g = d.generation;
    let Some(n) = d.nav.as_mut() else { return };
    let Some(view) = n.items.get(i).and_then(|it| it.view.clone()) else {
        return;
    };
    let Some(c) = n.cubes.get_mut(&i) else { return };
    c.seq = c.seq.wrapping_add(1);
    let mut p = n.cube_source.clone();
    if !p.is_object() {
        return;
    }
    p["view"] = view;
    p["fields"] = json!(c.chosen);
    let seq = c.seq;
    app.run(
        Call {
            id: NAVIGATE,
            params: p,
        },
        Then::GetData(Step::Fields(g, i, seq)),
    );
}

/// The snapshot's table names, lower case.
fn taken(app: &App) -> Vec<String> {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/tables"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .map(str::to_lowercase)
        .collect()
}

/// The table names of the checked items: the item's name, else `Name (2)`, `Name (3)`… the first
/// one no table and no other checked item has. The dots of an item of a database's flat list
/// (reached by `{[Schema=…,Item=…]}`) become spaces, as Desktop names `public.sales` `public
/// sales` (`database`: the items come through a connector; docs/formats/desktop-connectors.md).
/// An item of a hierarchical Navigator (`database.table`, `catalog.schema.table`) is named after
/// its table alone, as Desktop named Impala's `default › sales` `sales`. A Smartsheet sheet or
/// report listed under the root's `Sheets` or `Reports` is named after itself.
pub fn table_names(items: &[&Item], taken: &[String], database: bool) -> Vec<String> {
    let mut used: Vec<String> = taken.to_vec();
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        let smartsheet = database
            && matches!(it.kind.as_str(), "Sheet" | "Report")
            && it.m.contains("SmartsheetGlobal.Contents(");
        let name = if let Some(own) = ["Sheets › ", "Reports › "]
            .iter()
            .find_map(|folder| it.name.strip_prefix(folder))
            .filter(|_| smartsheet)
        {
            own.to_string()
        } else if database && it.m.contains("{[Schema=") {
            it.name.replace('.', " ")
        } else if let Some(leaf) = leaf_name(it).filter(|_| database) {
            leaf.to_string()
        } else {
            it.name.clone()
        };
        let base = if name.trim().is_empty() {
            "Query".to_string()
        } else {
            name.trim().to_string()
        };
        let name = std::iter::once(base.clone())
            .chain((2..10_000).map(|i| format!("{base} ({i})")))
            .find(|n| !used.contains(&n.to_lowercase()))
            .unwrap_or(base);
        used.push(name.to_lowercase());
        out.push(name);
    }
    out
}

/// The table's own name of a hierarchical Navigator's item: the part of its name after a dot
/// that its query's last `{[Name=…]}` navigation step names (`default.sales` and
/// `default_Schema{[Name="sales",Kind="Table"]}[Data]` give `sales`). The part is matched
/// against that step's text literal, so a table whose name holds a dot keeps it whole.
fn leaf_name(it: &Item) -> Option<&str> {
    const KEY: &str = "{[Name=";
    let at = it.m.rfind(KEY)?.checked_add(KEY.len())?;
    let literal = it.m.get(at..)?;
    it.name
        .match_indices('.')
        .filter_map(|(i, _)| it.name.get(i.checked_add(1)?..))
        .find(|leaf| {
            !leaf.trim().is_empty()
                && literal
                    .strip_prefix(m_text(leaf).as_str())
                    .is_some_and(|rest| rest.starts_with(',') || rest.starts_with(']'))
        })
}

/// `s` as an M text literal, escaped as BIcraft's Navigators write it (bicraft-data's `m_text`).
fn m_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len().saturating_add(2));
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\"\""),
            '#' => out.push_str("#(#)"),
            '\r' => out.push_str("#(cr)"),
            '\n' => out.push_str("#(lf)"),
            '\t' => out.push_str("#(tab)"),
            c if c.is_control() => out.push_str(&format!("#({:04X})", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The `source.load` call of the checked items.
pub fn load_call(app: &App) -> Option<Call> {
    let n = app.cmd.get_data.as_ref()?.nav.as_ref()?;
    let items: Vec<&Item> = n.checked.iter().filter_map(|i| n.items.get(*i)).collect();
    if items.is_empty() {
        return None;
    }
    let names = table_names(&items, &taken(app), !n.connectors.is_empty());
    let tables: Vec<Value> = items
        .iter()
        .zip(names)
        .map(|(it, name)| json!({"name": name, "m": it.m}))
        .collect();
    let mut params = json!({"tables": tables});
    source_params(&mut params, n);
    if n.expand_records {
        params["expand_records"] = json!(true);
    }
    Some(Call { id: LOAD, params })
}

pub fn load(app: &mut App) {
    let Some(c) = load_call(app) else { return };
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    d.problem = None;
    d.loading = Some(c.params.clone());
    let g = d.generation;
    app.run(c, Then::GetData(Step::Load(g)));
}

/// A folder's list for the Power Query editor: with its files' contents, which Combine files reads
/// and a load leaves out, where the Navigator's query takes them away.
fn whole_list(m: &str) -> String {
    let source = m
        .strip_prefix("let\n    Source = Folder.Files(")
        .and_then(|_| m.split_once(",\n    #\"Removed Other Columns\" = Table.SelectColumns(Source,"));
    match source {
        Some((source, _)) => format!("{source}\nin\n    Source"),
        None => m.to_string(),
    }
}

/// Transform data: the checked items open in the Power Query editor as new queries (named as
/// Load would name their tables); Close & Apply there loads them.
fn transform(app: &mut App) {
    let Some(c) = load_call(app) else { return };
    let new: Vec<(String, String)> = c.params["tables"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| (s(t, "name"), whole_list(&s(t, "m"))))
        .collect();
    let root = c.params["data_root"].as_str().map(str::to_string);
    app.cmd.get_data = None;
    crate::pq_editor::open(app, new, root);
}

/// What a click in the dialog asks for (applied after drawing).
enum Act {
    Connect,
    /// Sign in with Microsoft Entra ID (FHIR, BigQuery (Microsoft Entra ID)).
    SignIn,
    Browse,
    /// Browse… beside the authority's file.
    BrowseAuthority,
    Select(usize),
    /// The marks for a missing value of item `i` are made blank, or kept as texts again.
    Marks(usize),
    /// Load makes columns of the records' fields, or no longer.
    ExpandRecords(bool),
    /// A field of cube item `i` was checked or unchecked.
    Fields(usize),
    Load,
    Transform,
    /// The Navigator's level above the one shown ([`GetData::levels`]).
    Up,
    Back,
    EnterData,
    Blank,
}

/// Draws the open dialog.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.get_data.take() else {
        return;
    };
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let mut open = true;
    let mut close = false;
    let mut acts = Vec::new();
    let title = if d.nav.is_some() {
        l.t("Navigator", "Navigateur")
    } else {
        l.t("Get data", "Obtenir des données")
    };
    if d.source == Source::Databricks {
        d.cloud.links_now = crate::large_results::shown(app, &d.cloud.server);
    }
    let browse = app.shell.pick_data.is_some();
    let files: Vec<String> = match (&app.files, app.workspace()) {
        (Some(Ok(f)), Some(_)) => f.iter().map(|f| f.path.clone()).take(MAX_LISTED).collect(),
        _ => Vec::new(),
    };
    egui::Window::new(title)
        .id(egui::Id::unique("bicraft-get-data"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 760.0);
            if d.nav.is_none() {
                widgets::dialog_body(ui, "bicraft-get-data-body", |ui| {
                    gallery(ui, &mut d, l, &t, browse, &files, &mut acts)
                });
                gallery_footer(ui, &d, l, &mut acts, &mut close);
            } else {
                widgets::dialog_body(ui, "bicraft-navigator-body", |ui| {
                    navigator(ui, &mut d, l, &t, &mut acts)
                });
                navigator_footer(ui, &d, l, &t, &mut acts, &mut close);
            }
        });
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    // the sign-in page opens in the system browser; a pending sign-in is followed
    if let Some(u) = d.sign_in.open_url.take() {
        ctx.open_url(egui::OpenUrl::new_tab(u));
    }
    if d.sign_in.state.as_ref().is_some_and(|s| s.state == "pending") {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(SIGN_IN_POLL_SECS));
    }
    let now = ctx.input(|i| i.time);
    app.cmd.get_data = (open && !close).then_some(d);
    follow_sign_in(app, now);
    let (mut browse_go, mut authority_go) = (false, false);
    for a in acts {
        match a {
            Act::Connect => connect(app),
            Act::SignIn => sign_in(app),
            Act::Browse => browse_go = true,
            Act::BrowseAuthority => authority_go = true,
            Act::Select(i) => select(app, i),
            Act::ExpandRecords(on) => {
                if let Some(n) = app.cmd.get_data.as_mut().and_then(|d| d.nav.as_mut()) {
                    n.expand_records = on;
                }
            }
            Act::Marks(i) => {
                let nav = app.cmd.get_data.as_mut().and_then(|d| d.nav.as_mut());
                if let Some(item) = nav.and_then(|n| n.items.get_mut(i)) {
                    item.swap_marks();
                }
                select(app, i);
            }
            Act::Fields(i) => cube_fields(app, i),
            Act::Load => load(app),
            Act::Transform => transform(app),
            Act::Up => up_level(app),
            Act::Back => {
                if let Some(d) = app.cmd.get_data.as_mut() {
                    d.nav = None;
                    d.levels.clear();
                    d.next_levels = None;
                    d.problem = None;
                    d.generation = d.generation.wrapping_add(1);
                }
            }
            Act::EnterData => {
                app.cmd.get_data = None;
                crate::enter_data::open(app);
            }
            Act::Blank => {
                app.cmd.get_data = None;
                crate::form::open(app, "table.import", json!({}));
            }
        }
    }
    pick(app, browse_go);
    let key = egui::Id::unique("get_data.authority");
    let title = app.lang.t("Authority's file", "Fichier de l'autorité");
    let picked = app.pick_data_at(key, authority_go, title, Some(&["pem", "crt", "cer"]));
    if let (Some(p), Some(d)) = (picked, app.cmd.get_data.as_mut()) {
        d.sql.ca_file = p.display().to_string();
    }
}

/// Browse…: the shell's data dialog, started when `go`; its path is taken on the frame it is
/// picked (every frame while the dialog is open).
fn pick(app: &mut App, go: bool) {
    let l = app.lang;
    let Some(d) = app.cmd.get_data.as_ref() else {
        return;
    };
    let source = d.source;
    let key = egui::Id::unique("get_data.browse");
    let picked = app.pick_data_at(key, go, source.text(l), source.extensions());
    if let (Some(p), Some(d)) = (picked, app.cmd.get_data.as_mut()) {
        d.path = p.display().to_string();
        // a file picked is read at once, as its name typed and Enter is; a folder has choices left
        if d.source.extensions().is_some() {
            connect(app);
        }
    }
}

/// A vertical rule of a fixed height between two columns (`ui.separator()` in a row takes the
/// whole available height, and an auto-sized window then grows every frame).
fn rule(ui: &mut Ui, t: &Tokens, height: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(9.0, height), egui::Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        egui::Stroke::new(1.0, t.separator),
    );
}

/// Whether `source.credentials` of `kind` takes a certificate authority's file.
pub(crate) fn has_authority(kind: &str) -> bool {
    matches!(
        kind,
        "sqlserver"
            | "postgresql"
            | "mysql"
            | "mariadb"
            | "vertica"
            | "datavirtuality"
            | "netezza"
            | "db2"
            | "informix"
            | "saphana"
            | "clickhouse"
            | "exasol"
            | "oracle"
            | "starburst"
            | "spark"
            | "impala"
            | "hivellap"
            | "azurehivellap"
    )
}

/// The box of the file of a private certificate authority; true: Browse… was clicked.
pub(crate) fn authority_row(ui: &mut Ui, path: &mut String, browse: bool, l: Lang) -> bool {
    let tip = l.t(
        "Only for a server whose certificate the system does not know, such as a self-signed one: the PEM file of the certificate or of the authority that signed it. The certificate and the server's name are checked all the same.",
        "Seulement pour un serveur dont le système ne connaît pas le certificat, par exemple auto-signé : le fichier PEM du certificat ou de l'autorité qui l'a signé. Le certificat et le nom du serveur restent vérifiés.",
    );
    ui.horizontal(|ui| {
        let r = ui.add_sized(
            [110.0, 20.0],
            egui::Label::new(l.t("Authority's file", "Fichier de l'autorité")),
        );
        ui.add(
            crate::text_box::TextEdit::singleline(path)
                .char_limit(4096)
                .desired_width(if browse { 230.0 } else { 330.0 })
                .hint_text(l.t("Optional", "Facultatif")),
        )
        .labelled_by(r.id)
        .on_hover_text(tip);
        browse
            && ui
                .button(l.t("Browse…", "Parcourir…"))
                .on_hover_text(tip)
                .clicked()
    })
    .inner
}

fn labelled_text(ui: &mut Ui, label: &str, value: &mut String, width: f32) -> egui::Response {
    ui.horizontal(|ui| {
        let r = ui.add_sized([110.0, 20.0], egui::Label::new(label));
        ui.add(
            crate::text_box::TextEdit::singleline(value)
                .char_limit(4096)
                .desired_width(width),
        )
        .labelled_by(r.id)
    })
    .inner
}

#[allow(clippy::too_many_arguments)]
fn gallery(
    ui: &mut Ui,
    d: &mut GetData,
    l: Lang,
    t: &Tokens,
    browse: bool,
    files: &[String],
    acts: &mut Vec<Act>,
) {
    // the list leaves room for its title and Other below it
    let list_h = (ui.available_height() - 130.0).clamp(120.0, 560.0);
    ui.horizontal_top(|ui| {
        // the sources
        ui.vertical(|ui| {
            ui.set_width(220.0);
            ui.label(RichText::new(l.t("Sources", "Sources")).font(theme::bold(13.0)));
            let hint = l.t("Search sources", "Rechercher une source");
            let search = ui
                .add(
                    crate::text_box::TextEdit::singleline(&mut d.search)
                        .hint_text(hint)
                        .char_limit(100)
                        .desired_width(200.0),
                )
                .accessible_name(hint);
            // Enter picks the first source found
            let enter = search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let shown: Vec<Source> = Source::ALL
                .into_iter()
                .filter(|s| s.found(&d.search, l))
                .collect();
            let first = shown
                .first()
                .copied()
                .filter(|_| enter && !d.search.trim().is_empty());
            // the list scrolls, so the dialog (centred, not resizable) stays within the window
            egui::ScrollArea::vertical()
                .id_salt("get-data-sources")
                .animated(false)
                .auto_shrink([false, false])
                .max_height((list_h - 26.0).max(80.0))
                .show(ui, |ui| {
                    if shown.is_empty() {
                        let none = l.t("No source found", "Aucune source trouvée");
                        let r = ui.label(RichText::new(none).color(t.text_dim));
                        crate::keyboard::live_region(ui.ctx(), r.id, none);
                    }
                    for src in shown {
                        let on = d.source == src;
                        let r = ui.horizontal(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                            icons::paint(ui.painter(), rect, src.icon(), t.text, false);
                            ui.selectable_label(on, src.text(l))
                        });
                        let entered = first == Some(src);
                        if (r.inner.clicked() && !on) || entered {
                            // a click goes on to what the source asks; the arrows stay in the list
                            d.focus = entered || r.inner.clicked_by(egui::PointerButton::Primary);
                            d.source = src;
                            d.picked = true;
                            d.problem = None;
                            // the sign-in shown was the last entry's
                            d.sign_in.state = None;
                            d.sign_in.key = None;
                            d.sign_in.opened = None;
                        }
                    }
                });
            ui.separator();
            ui.label(RichText::new(l.t("Other", "Autres")).font(theme::bold(13.0)));
            if ui
                .selectable_label(false, l.t("Enter data", "Entrer des données"))
                .on_hover_text(l.t("Type or paste a table", "Saisissez ou collez une table"))
                .clicked()
            {
                acts.push(Act::EnterData);
            }
            if ui
                .selectable_label(false, l.t("Blank query", "Requête vide"))
                .on_hover_text(l.t(
                    "A table from Power Query (M), CSV text or DAX (Import table)",
                    "Une table depuis du Power Query (M), du texte CSV ou du DAX (Importer une table)",
                ))
                .clicked()
            {
                acts.push(Act::Blank);
            }
        });
        rule(ui, t, 300.0);
        // the source picked
        ui.vertical(|ui| {
            ui.label(RichText::new(d.source.text(l)).font(theme::bold(15.0)));
            ui.label(RichText::new(d.source.about(l)).color(t.text_dim));
            ui.add_space(8.0);
            let first = std::mem::take(&mut d.focus);
            if first {
                crate::text_box::focus_next(ui.ctx());
            }
            if d.source.is_database() {
                sql_fields(ui, &mut d.sql, (d.source, browse), l, t, acts);
            } else if d.source.is_cloud() {
                cloud_fields(ui, &mut d.cloud, d.source, l, t, acts);
                if d.source == Source::Databricks {
                    ui.add_space(6.0);
                    let mut on = d.cloud.links.unwrap_or(d.cloud.links_now);
                    if crate::large_results::switch(ui, &mut on, l, t).changed() {
                        d.cloud.links = Some(on);
                    }
                }
            } else if d.source.is_url() {
                url_fields(ui, d, l, t, acts);
            } else if d.source.is_storage() {
                storage_fields(ui, &mut d.storage, d.source, l, t, acts);
            } else if d.source.is_other() {
                other_fields(ui, &mut d.other, d.source, l, t, acts);
            } else if d.source.is_service() {
                service_fields(ui, &mut d.service, d.source, l, t, acts);
            } else {
                file_fields(ui, d, l, browse, files, acts);
            }
            if d.source.entra_sign_in() {
                entra_sign_in_fields(ui, d, l, t, acts);
            }
            if first {
                crate::text_box::focus_done(ui.ctx());
            }
            if let Some(p) = &d.problem {
                ui.add_space(4.0);
                ui.label(RichText::new(format!("⚠ {p}")).color(t.warn));
            }
        });
    });
}

/// Whether the fields of the source picked are filled enough to connect.
fn ready(d: &GetData) -> bool {
    match d.source {
        s if s.is_database() => {
            !d.sql.server.trim().is_empty()
                && (!s.takes_database() || s.database_optional() || !d.sql.database.trim().is_empty())
        }
        Source::Snowflake | Source::Databricks => {
            !d.cloud.server.trim().is_empty() && !d.cloud.warehouse.trim().is_empty()
        }
        Source::BigQuery
        | Source::SalesforceObjects
        | Source::SalesforceReports
        | Source::GoogleAnalytics => true,
        Source::GoogleSheets => !d.cloud.server.trim().is_empty(),
        // a KQL database's query URI serves one database
        Source::KqlDatabase => !d.cloud.server.trim().is_empty() && !d.cloud.database.trim().is_empty(),
        Source::Kusto
        | Source::Dataverse
        | Source::DataverseLegacy
        | Source::BusinessCentral
        | Source::CosmosDb
        | Source::CosmosDbV2
        | Source::ResourceGraph => !d.cloud.server.trim().is_empty(),
        s if s.is_storage() => !d.storage.account.trim().is_empty(),
        Source::Web | Source::OData | Source::SharePointFolder | Source::SharePointList | Source::Hdfs => {
            !d.url.trim().is_empty()
        }
        Source::Odbc | Source::OleDb => !d.other.connection_string.trim().is_empty(),
        s if s.is_nav() => !d.other.url.trim().is_empty() && !d.other.company.trim().is_empty(),
        Source::ActiveDirectory => !d.other.url.trim().is_empty(),
        // without a URL: the access key's buckets
        Source::AmazonS3 => true,
        Source::FabricSql | Source::FabricSqlAnalytics => {
            !d.service.workspace.trim().is_empty() && !d.service.item.trim().is_empty()
        }
        Source::CostManagement => {
            !d.service.location.trim().is_empty() && !d.service.months.trim().is_empty()
        }
        // the signed-in user's calendars, the token's sheets, the account's Synapse
        // workspaces: nothing to type
        Source::OutlookCalendar
        | Source::Smartsheet
        | Source::SynapseWorkspace
        | Source::FabricWarehouse
        | Source::FabricLakehouse => true,
        s if s.is_service() => !d.service.location.trim().is_empty(),
        // a script runs only once the user allows it
        s if s.is_script() => !d.other.script.trim().is_empty() && d.other.allow_script,
        _ => !d.path.trim().is_empty(),
    }
}

/// Connect (greyed, with the reason, until the fields are filled) and Cancel.
fn gallery_footer(ui: &mut Ui, d: &GetData, l: Lang, acts: &mut Vec<Act>, close: &mut bool) {
    let primary = widgets::Primary {
        label: l.t("Connect", "Se connecter"),
        enabled: !d.busy && ready(d),
        why: if d.busy {
            l.t("Loading…", "Chargement…")
        } else if d.source.is_script() && !d.other.allow_script {
            l.t(
                "Allow the script to run first.",
                "Autorisez d'abord l'exécution du script.",
            )
        } else {
            l.t(
                "Fill in the source's fields first.",
                "Remplissez d'abord les champs de la source.",
            )
        },
    };
    let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |ui| {
        if d.busy {
            ui.spinner();
        }
    });
    if footer.ok() {
        acts.push(Act::Connect);
    }
    *close |= footer.cancel.clicked();
}

/// A SQL Server, PostgreSQL, MySQL, Db2, Informix, SAP HANA or Hive LLAP database, a Spark or Impala server, one of
/// Azure's or Amazon Redshift: server, database (none for SAP HANA, Exasol, Spark and Impala), an
/// optional SQL statement (not for the Azure PostgreSQL and MySQL, Amazon Redshift, Exasol, Spark,
/// Impala and Hive LLAP functions), Spark's protocol, Hive LLAP's transport or Exasol's encryption,
/// a login (or Impala's anonymous access).
fn sql_fields(
    ui: &mut Ui,
    f: &mut SqlForm,
    (source, browse): (Source, bool),
    l: Lang,
    t: &Tokens,
    acts: &mut Vec<Act>,
) {
    let enter = |ui: &Ui, r: &egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let hint = match source {
        Source::Postgres | Source::MySql | Source::Db2 => l.t("host or host:port", "hôte ou hôte:port"),
        Source::MariaDb => l.t(
            "host, host:port or host:port;database (default port 3306)",
            "hôte, hôte:port ou hôte:port;base (port 3306 par défaut)",
        ),
        Source::Informix => l.t(
            "host:port, the port of the server's DRDA listener",
            "hôte:port, le port de l'écouteur DRDA du serveur",
        ),
        Source::Hana => l.t(
            "host or host:port (default 30015), or <instance>.hanacloud.ondemand.com:443",
            "hôte ou hôte:port (30015 par défaut), ou <instance>.hanacloud.ondemand.com:443",
        ),
        Source::Spark if f.http => l.t(
            "http[s]://host[:port][/path] (default port 10001, path /cliservice)",
            "http[s]://hôte[:port][/chemin] (port 10001 et chemin /cliservice par défaut)",
        ),
        Source::Spark => l.t("host or host:port (default 10000)", "hôte ou hôte:port (10000 par défaut)"),
        Source::Impala => l.t("host or host:port (default 21050)", "hôte ou hôte:port (21050 par défaut)"),
        Source::HiveLlap if f.http => l.t(
            "http[s]://host[:port][/path] (default port 10501, path /cliservice)",
            "http[s]://hôte[:port][/chemin] (port 10501 et chemin /cliservice par défaut)",
        ),
        Source::HiveLlap => l.t("host or host:port (default 10500)", "hôte ou hôte:port (10500 par défaut)"),
        Source::AzureHiveLlap => l.t(
            "<cluster>.azurehdinsight.net (HTTPS, port 443 and path /hive2 by default)",
            "<cluster>.azurehdinsight.net (HTTPS, port 443 et chemin /hive2 par défaut)",
        ),
        Source::AzureSql => l.t("<server>.database.windows.net", "<serveur>.database.windows.net"),
        Source::AzureSynapse => l.t(
            "<workspace>.sql.azuresynapse.net, or <workspace>-ondemand.sql.azuresynapse.net for the serverless endpoint",
            "<espace>.sql.azuresynapse.net, ou <espace>-ondemand.sql.azuresynapse.net pour le point de terminaison serverless",
        ),
        Source::AzureSqlMi => l.t(
            "<instance>.public.<zone>.database.windows.net,3342 (public endpoint) or <instance>.<zone>.database.windows.net",
            "<instance>.public.<zone>.database.windows.net,3342 (point de terminaison public) ou <instance>.<zone>.database.windows.net",
        ),
        Source::AzurePostgres => l.t(
            "<server>.postgres.database.azure.com",
            "<serveur>.postgres.database.azure.com",
        ),
        Source::AzureMySql => l.t("<server>.mysql.database.azure.com", "<serveur>.mysql.database.azure.com"),
        Source::AzureHorizonDb => l.t(
            "<cluster>.rw.<id>.<region>.horizondb.azure.com, optionally :port (default 5432)",
            "<cluster>.rw.<id>.<région>.horizondb.azure.com, avec :port en option (5432 par défaut)",
        ),
        Source::Redshift => l.t(
            "<cluster>.<id>.<region>.redshift.amazonaws.com or <workgroup>.<account>.<region>.redshift-serverless.amazonaws.com, optionally :port (default 5439)",
            "<cluster>.<id>.<région>.redshift.amazonaws.com ou <groupe>.<compte>.<région>.redshift-serverless.amazonaws.com, avec :port en option (5439 par défaut)",
        ),
        Source::Vertica => l.t("host or host:port (default 5433)", "hôte ou hôte:port (5433 par défaut)"),
        Source::DataVirtuality => l.t(
            "host or host:port (default 35433, the server's encrypted port)",
            "hôte ou hôte:port (35433 par défaut, le port chiffré du serveur)",
        ),
        Source::SingleStore => l.t("host or host:port (default 3306)", "hôte ou hôte:port (3306 par défaut)"),
        Source::ClickHouse => l.t("host or host:port (default 8443)", "hôte ou hôte:port (8443 par défaut)"),
        Source::Starburst | Source::StarburstEntra => {
            l.t("host or host:port (default 443)", "hôte ou hôte:port (443 par défaut)")
        }
        Source::Oracle => l.t(
            "host, host:port/service_name or tcps://host:port/service_name (default port 1521); no connect descriptor or tnsnames alias",
            "hôte, hôte:port/nom_de_service ou tcps://hôte:port/nom_de_service (port 1521 par défaut) ; ni descripteur de connexion ni alias tnsnames",
        ),
        Source::Netezza => l.t("host or host:port (default 5480)", "hôte ou hôte:port (5480 par défaut)"),
        Source::Exasol => l.t(
            "host, host1..3 range or host,host list, optionally :port (default 8563); host/FINGERPRINT pins the certificate",
            "hôte, plage hôte1..3 ou liste hôte,hôte, avec :port en option (8563 par défaut) ; hôte/EMPREINTE épingle le certificat",
        ),
        _ => l.t(
            "host, host,port or host\\instance",
            "hôte, hôte,port ou hôte\\instance",
        ),
    };
    let r = labelled_text(ui, l.t("Server", "Serveur"), &mut f.server, 330.0).on_hover_text(hint);
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    if source.takes_database() {
        let starburst = source.is_starburst();
        let label = if starburst {
            l.t("Catalog", "Catalogue")
        } else {
            l.t("Database", "Base de données")
        };
        let mut r = labelled_text(ui, label, &mut f.database, 330.0);
        if starburst {
            r = r.on_hover_text(l.t(
                "Optional: empty lists every catalog",
                "Facultatif : vide, tous les catalogues sont listés",
            ));
        } else if source.database_optional() {
            r = r.on_hover_text(l.t(
                "Optional: empty lists every database",
                "Facultatif : vide, toutes les bases sont listées",
            ));
        }
        if enter(ui, &r) {
            acts.push(Act::Connect);
        }
    }
    if matches!(source, Source::Spark | Source::HiveLlap) {
        let label = if source == Source::Spark {
            l.t("Protocol", "Protocole")
        } else {
            l.t("Thrift transport", "Transport Thrift")
        };
        ui.horizontal(|ui| {
            ui.add_sized([110.0, 20.0], egui::Label::new(label));
            ui.radio_value(&mut f.http, false, l.t("Standard (TCP)", "Standard (TCP)"));
            ui.radio_value(&mut f.http, true, "HTTP");
        });
    }
    if source == Source::Spark {
        ui.checkbox(
            &mut f.by_database,
            l.t("Hierarchical navigation", "Navigation hiérarchique"),
        )
        .on_hover_text(l.t(
            "The tables under their databases, instead of one list",
            "Les tables sous leurs bases de données, au lieu d'une seule liste",
        ));
    }
    if source == Source::Exasol {
        let mut encrypted = !f.plain;
        ui.checkbox(&mut encrypted, l.t("Encrypted (TLS)", "Chiffré (TLS)"));
        f.plain = !encrypted;
    }
    if source.takes_statement() {
        ui.horizontal_top(|ui| {
            let r = ui.add_sized(
                [110.0, 20.0],
                egui::Label::new(l.t("SQL statement", "Instruction SQL")),
            );
            ui.add(
                crate::text_box::TextEdit::multiline(&mut f.query)
                    .char_limit(256 * 1024)
                    .desired_rows(3)
                    .desired_width(330.0)
                    .hint_text(l.t("Optional", "Facultatif")),
            )
            .labelled_by(r.id);
        });
    }
    ui.add_space(6.0);
    let heading = match source {
        Source::Postgres | Source::AzurePostgres | Source::AzureHorizonDb => {
            l.t("PostgreSQL user", "Utilisateur PostgreSQL")
        }
        Source::MySql | Source::AzureMySql => l.t("MySQL user", "Utilisateur MySQL"),
        Source::MariaDb => l.t("MariaDB user", "Utilisateur MariaDB"),
        Source::SingleStore => l.t("SingleStore user", "Utilisateur SingleStore"),
        Source::Db2 => l.t("Db2 user", "Utilisateur Db2"),
        Source::Informix => l.t("Informix user", "Utilisateur Informix"),
        Source::Hana => l.t("SAP HANA user", "Utilisateur SAP HANA"),
        Source::Spark => l.t("Spark user", "Utilisateur Spark"),
        Source::Impala => l.t("Impala user", "Utilisateur Impala"),
        Source::HiveLlap | Source::AzureHiveLlap => l.t("Hive LLAP user", "Utilisateur Hive LLAP"),
        Source::Redshift => l.t("Amazon Redshift user", "Utilisateur Amazon Redshift"),
        Source::Vertica => l.t("Vertica user", "Utilisateur Vertica"),
        Source::DataVirtuality => l.t("Data Virtuality user", "Utilisateur Data Virtuality"),
        Source::ClickHouse => l.t("ClickHouse user", "Utilisateur ClickHouse"),
        Source::Starburst => l.t("Starburst user", "Utilisateur Starburst"),
        Source::Exasol => l.t("Exasol user", "Utilisateur Exasol"),
        Source::Oracle => l.t("Oracle user", "Utilisateur Oracle"),
        Source::Netezza => l.t("Netezza user", "Utilisateur Netezza"),
        Source::StarburstEntra => "Microsoft Entra ID",
        _ => l.t("SQL Server login", "Identifiant SQL Server"),
    };
    ui.label(RichText::new(heading).font(theme::bold(13.0)));
    if source == Source::StarburstEntra {
        // an access token, kept in the password field and emptied once sent
        secret_field(ui, l.t("Access token", "Jeton d'accès"), &mut f.password, acts);
        ui.label(
            RichText::new(l.t(
                "A Microsoft Entra access token for the server, used as given until it expires. Kept in memory for this session only, never in the file. Empty: the token entered before for this server, else its sign-in below (with the scope of the server's own Entra application), else the user name and password entered for it in the Starburst entry, else BICRAFT_STARBURST_USER and BICRAFT_STARBURST_PASSWORD.",
                "Un jeton d'accès Microsoft Entra pour le serveur, utilisé tel quel jusqu'à son expiration. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi pour ce serveur, sinon la session ouverte pour lui ci-dessous (avec l'étendue de l'application Entra du serveur), sinon l'utilisateur et le mot de passe saisis pour lui dans l'entrée Starburst, sinon BICRAFT_STARBURST_USER et BICRAFT_STARBURST_PASSWORD.",
            ))
            .color(t.text_dim),
        );
        return;
    }
    if source == Source::Impala {
        ui.checkbox(
            &mut f.anonymous,
            l.t(
                "Anonymous access (no user name)",
                "Accès anonyme (sans nom d'utilisateur)",
            ),
        );
    }
    labelled_text(ui, l.t("User name", "Nom d'utilisateur"), &mut f.user, 200.0);
    let r = ui
        .horizontal(|ui| {
            let r = ui.add_sized([110.0, 20.0], egui::Label::new(l.t("Password", "Mot de passe")));
            ui.add(
                crate::text_box::TextEdit::singleline(&mut f.password.0)
                    .password(true)
                    // an Azure PostgreSQL or MySQL server takes a Microsoft Entra access token
                    // as the password
                    .char_limit(
                        if matches!(
                            source,
                            Source::AzurePostgres | Source::AzureMySql | Source::AzureHorizonDb
                        ) {
                            16 * 1024
                        } else {
                            128
                        },
                    )
                    .desired_width(200.0),
            )
            .labelled_by(r.id)
        })
        .inner;
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    if has_authority(source.kind()) && authority_row(ui, &mut f.ca_file, browse, l) {
        acts.push(Act::BrowseAuthority);
    }
    let note = match source {
        Source::Postgres =>         l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_POSTGRESQL_USER and BICRAFT_POSTGRESQL_PASSWORD. Kerberos and GSSAPI sign-in are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_POSTGRESQL_USER et BICRAFT_POSTGRESQL_PASSWORD. Les connexions Kerberos et GSSAPI ne sont pas prises en charge.",
        ),
        Source::MySql => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_MYSQL_USER and BICRAFT_MYSQL_PASSWORD. Without TLS, a server that asks for the password itself (caching_sha2_password's full authentication) is refused.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_MYSQL_USER et BICRAFT_MYSQL_PASSWORD. Sans TLS, un serveur qui demande le mot de passe lui-même (authentification complète de caching_sha2_password) est refusé.",
        ),
        Source::MariaDb => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_MARIADB_USER and BICRAFT_MARIADB_PASSWORD. mysql_native_password, or the password itself inside TLS; MariaDB's ed25519 and PARSEC sign-in are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_MARIADB_USER et BICRAFT_MARIADB_PASSWORD. mysql_native_password, ou le mot de passe lui-même dans TLS ; les connexions ed25519 et PARSEC de MariaDB ne sont pas prises en charge.",
        ),
        Source::AzurePostgres => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_POSTGRESQL_USER and BICRAFT_POSTGRESQL_PASSWORD. The user name goes as typed (user@server for servers that ask for it). For a Microsoft Entra sign-in, type the Entra user or group and an access token as the password.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_POSTGRESQL_USER et BICRAFT_POSTGRESQL_PASSWORD. Le nom d'utilisateur part tel que saisi (utilisateur@serveur pour les serveurs qui le demandent). Pour une connexion Microsoft Entra, saisissez l'utilisateur ou le groupe Entra et un jeton d'accès comme mot de passe.",
        ),
        Source::AzureMySql => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_MYSQL_USER and BICRAFT_MYSQL_PASSWORD. The user name goes as typed (user@server for servers that ask for it). For a Microsoft Entra sign-in, type the Entra user or group and an access token as the password.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_MYSQL_USER et BICRAFT_MYSQL_PASSWORD. Le nom d'utilisateur part tel que saisi (utilisateur@serveur pour les serveurs qui le demandent). Pour une connexion Microsoft Entra, saisissez l'utilisateur ou le groupe Entra et un jeton d'accès comme mot de passe.",
        ),
        Source::SingleStore => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_MYSQL_USER and BICRAFT_MYSQL_PASSWORD (SingleStore runs through the MySQL connector). A database user and its password only; Windows (Kerberos) sign-in is not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_MYSQL_USER et BICRAFT_MYSQL_PASSWORD (SingleStore passe par le connecteur MySQL). Un utilisateur de base de données et son mot de passe seulement ; la connexion Windows (Kerberos) n'est pas prise en charge.",
        ),
        Source::AzureHorizonDb => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_POSTGRESQL_USER and BICRAFT_POSTGRESQL_PASSWORD. The password goes through SCRAM-SHA-256 inside TLS. For a Microsoft Entra sign-in, type the Entra user and an access token as the password; service principals are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_POSTGRESQL_USER et BICRAFT_POSTGRESQL_PASSWORD. Le mot de passe passe par SCRAM-SHA-256 dans TLS. Pour une connexion Microsoft Entra, saisissez l'utilisateur Entra et un jeton d'accès comme mot de passe ; les principaux de service ne sont pas pris en charge.",
        ),
        Source::Redshift => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_POSTGRESQL_USER and BICRAFT_POSTGRESQL_PASSWORD. A database user and its password only: IAM and Microsoft Entra sign-in are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_POSTGRESQL_USER et BICRAFT_POSTGRESQL_PASSWORD. Un utilisateur de base de données et son mot de passe seulement : les connexions IAM et Microsoft Entra ne sont pas prises en charge.",
        ),
        Source::ClickHouse => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_CLICKHOUSE_USER and BICRAFT_CLICKHOUSE_PASSWORD. A user name and its password only, sent in the request's headers over HTTPS; other sign-in methods are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_CLICKHOUSE_USER et BICRAFT_CLICKHOUSE_PASSWORD. Un nom d'utilisateur et son mot de passe seulement, envoyés dans les en-têtes de la requête par HTTPS ; les autres méthodes de connexion ne sont pas prises en charge.",
        ),
        Source::Starburst => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_STARBURST_USER and BICRAFT_STARBURST_PASSWORD. A user name and its password (basic authentication, sent over HTTPS only), or a user name alone for a server without passwords; Kerberos, OAuth, access tokens and Microsoft Entra sign-in are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_STARBURST_USER et BICRAFT_STARBURST_PASSWORD. Un nom d'utilisateur et son mot de passe (authentification de base, envoyée par HTTPS seulement), ou un nom d'utilisateur seul pour un serveur sans mot de passe ; les connexions Kerberos, OAuth, par jeton d'accès et Microsoft Entra ne sont pas prises en charge.",
        ),
        Source::Vertica => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_VERTICA_USER and BICRAFT_VERTICA_PASSWORD. A database user and its password only (SHA-512, MD5 or the password itself inside TLS); Kerberos and OAuth sign-in are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_VERTICA_USER et BICRAFT_VERTICA_PASSWORD. Un utilisateur de base de données et son mot de passe seulement (SHA-512, MD5 ou le mot de passe lui-même dans TLS) ; les connexions Kerberos et OAuth ne sont pas prises en charge.",
        ),
        Source::DataVirtuality => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_DATAVIRTUALITY_USER and BICRAFT_DATAVIRTUALITY_PASSWORD. A user name and its password only (basic authentication).",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_DATAVIRTUALITY_USER et BICRAFT_DATAVIRTUALITY_PASSWORD. Un nom d'utilisateur et son mot de passe seulement (authentification de base).",
        ),
        Source::AzureSql | Source::AzureSynapse | Source::AzureSqlMi => l.t(
            "Kept in memory for this session only, never in the file. Empty: the login entered before for this server, else BICRAFT_SQLSERVER_USER and BICRAFT_SQLSERVER_PASSWORD. The login goes as typed (login@server is accepted). For a Microsoft Entra sign-in, leave it empty and use Data source settings › Sign in….",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : les informations d'identification déjà saisies pour ce serveur, sinon BICRAFT_SQLSERVER_USER et BICRAFT_SQLSERVER_PASSWORD. L'identifiant part tel que saisi (identifiant@serveur est accepté). Pour une connexion Microsoft Entra, laissez-le vide et utilisez Paramètres de source de données › Se connecter….",
        ),
        Source::Db2 => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_DB2_USER and BICRAFT_DB2_PASSWORD. The server must accept TLS on its port (default 50000); Kerberos and encrypted user id and password sign-in are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_DB2_USER et BICRAFT_DB2_PASSWORD. Le serveur doit accepter TLS sur son port (50000 par défaut) ; les connexions Kerberos et à identifiant et mot de passe chiffrés ne sont pas prises en charge.",
        ),
        Source::Informix => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_INFORMIX_USER and BICRAFT_INFORMIX_PASSWORD. The server's DRDA listener must accept TLS; Kerberos and encrypted user id and password sign-in are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_INFORMIX_USER et BICRAFT_INFORMIX_PASSWORD. L'écouteur DRDA du serveur doit accepter TLS ; les connexions Kerberos et à identifiant et mot de passe chiffrés ne sont pas prises en charge.",
        ),
        Source::Hana => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_SAPHANA_USER and BICRAFT_SAPHANA_PASSWORD. A database user and its password only (SCRAM); Kerberos, SAML, JWT and X.509 sign-in are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_SAPHANA_USER et BICRAFT_SAPHANA_PASSWORD. Un utilisateur de base de données et son mot de passe seulement (SCRAM) ; les connexions Kerberos, SAML, JWT et X.509 ne sont pas prises en charge.",
        ),
        Source::Exasol => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_EXASOL_USER and BICRAFT_EXASOL_PASSWORD. A database user and its password only (sent encrypted with the server's RSA key); sign-in with an access token or an OpenID refresh token is not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_EXASOL_USER et BICRAFT_EXASOL_PASSWORD. Un utilisateur de base de données et son mot de passe seulement (envoyé chiffré par la clé RSA du serveur) ; la connexion par jeton d'accès ou jeton d'actualisation OpenID n'est pas prise en charge.",
        ),
        Source::Spark => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_SPARK_USER and BICRAFT_SPARK_PASSWORD. A user name and password only (SASL PLAIN, or HTTP basic authentication); Windows (Kerberos) sign-in is not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_SPARK_USER et BICRAFT_SPARK_PASSWORD. Un nom d'utilisateur et un mot de passe seulement (SASL PLAIN, ou authentification HTTP de base) ; la connexion Windows (Kerberos) n'est pas prise en charge.",
        ),
        Source::Impala => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_IMPALA_USER and BICRAFT_IMPALA_PASSWORD. A user name and password (SASL PLAIN) or anonymous access; Windows (Kerberos) sign-in is not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_IMPALA_USER et BICRAFT_IMPALA_PASSWORD. Un nom d'utilisateur et un mot de passe (SASL PLAIN) ou l'accès anonyme ; la connexion Windows (Kerberos) n'est pas prise en charge.",
        ),
        Source::HiveLlap => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_HIVELLAP_USER and BICRAFT_HIVELLAP_PASSWORD. A user name and password only (SASL PLAIN, or HTTP basic authentication); Windows (Kerberos) sign-in is not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_HIVELLAP_USER et BICRAFT_HIVELLAP_PASSWORD. Un nom d'utilisateur et un mot de passe seulement (SASL PLAIN, ou authentification HTTP de base) ; la connexion Windows (Kerberos) n'est pas prise en charge.",
        ),
        Source::Oracle => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_ORACLE_USER and BICRAFT_ORACLE_PASSWORD. A database user and its password only (O5LOGON); wallets, Kerberos, Windows and operating system sign-in are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_ORACLE_USER et BICRAFT_ORACLE_PASSWORD. Un utilisateur de base de données et son mot de passe seulement (O5LOGON) ; les connexions par portefeuille, Kerberos, Windows et par le système d'exploitation ne sont pas prises en charge.",
        ),
        Source::Netezza => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_NETEZZA_USER and BICRAFT_NETEZZA_PASSWORD. A database user and its password only; Kerberos sign-in is not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_NETEZZA_USER et BICRAFT_NETEZZA_PASSWORD. Un utilisateur de base de données et son mot de passe seulement ; la connexion Kerberos n'est pas prise en charge.",
        ),
        Source::AzureHiveLlap => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_AZUREHIVELLAP_USER and BICRAFT_AZUREHIVELLAP_PASSWORD. The cluster's login and password (HTTP basic authentication over TLS).",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_AZUREHIVELLAP_USER et BICRAFT_AZUREHIVELLAP_PASSWORD. L'identifiant et le mot de passe du cluster (authentification HTTP de base dans TLS).",
        ),
        _ =>         l.t(
            "Kept in memory for this session only, never in the file. Empty: the login entered before for this server, else BICRAFT_SQLSERVER_USER and BICRAFT_SQLSERVER_PASSWORD. Windows authentication is not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : les informations d'identification déjà saisies pour ce serveur, sinon BICRAFT_SQLSERVER_USER et BICRAFT_SQLSERVER_PASSWORD. L'authentification Windows n'est pas prise en charge.",
        ),
    };
    ui.label(RichText::new(note).color(t.text_dim));
}

/// A Snowflake account (server, warehouse, optional role and database), a Databricks warehouse
/// (server hostname, HTTP path, optional catalog) or an Azure Data Explorer cluster (cluster,
/// optional database), and the access token.
fn cloud_fields(ui: &mut Ui, f: &mut CloudForm, source: Source, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let enter = |ui: &Ui, r: &egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if source == Source::BigQuery {
        bigquery_fields(ui, f, l, t, acts);
        return;
    }
    if source == Source::GoogleSheets {
        google_sheets_fields(ui, f, l, t, acts);
        return;
    }
    if source == Source::GoogleAnalytics {
        google_analytics_fields(ui, f, l, t, acts);
        return;
    }
    if source.is_salesforce() {
        salesforce_fields(ui, f, l, t, acts);
        return;
    }
    if source == Source::Dataverse {
        dataverse_fields(ui, f, l, t, acts);
        return;
    }
    if source == Source::CosmosDb {
        cosmos_fields(ui, f, l, t, acts);
        return;
    }
    if source == Source::CosmosDbV2 {
        cosmos_v2_fields(ui, f, l, t, acts);
        return;
    }
    if source == Source::ResourceGraph {
        resource_graph_fields(ui, f, l, t, acts);
        return;
    }
    if source == Source::DataverseLegacy || source == Source::BusinessCentral {
        dynamics_fields(ui, f, source, l, t, acts);
        return;
    }
    let snow = source == Source::Snowflake;
    let kusto = matches!(source, Source::Kusto | Source::KqlDatabase);
    let (server, hint) = if source == Source::KqlDatabase {
        (
            l.t("Query URI", "URI de requête"),
            l.t(
                "The database's query URI, as its details in Fabric show it: https://<id>.kusto.fabric.microsoft.com",
                "L'URI de requête de la base, tel que ses détails le montrent dans Fabric : https://<id>.kusto.fabric.microsoft.com",
            ),
        )
    } else if kusto {
        (
            l.t("Cluster", "Cluster"),
            l.t(
                "The cluster's URL: https://<cluster>.<region>.kusto.windows.net",
                "L'URL du cluster : https://<cluster>.<région>.kusto.windows.net",
            ),
        )
    } else if snow {
        (
            l.t("Server", "Serveur"),
            l.t(
                "The account host: <account>.snowflakecomputing.com",
                "L'hôte du compte : <compte>.snowflakecomputing.com",
            ),
        )
    } else {
        (
            l.t("Server hostname", "Nom d'hôte du serveur"),
            l.t(
                "The workspace host, without https:// or a path",
                "L'hôte de l'espace de travail, sans https:// ni chemin",
            ),
        )
    };
    let r = labelled_text(ui, server, &mut f.server, 330.0).on_hover_text(hint);
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    if !kusto {
        let r = if snow {
            labelled_text(ui, l.t("Warehouse", "Entrepôt"), &mut f.warehouse, 330.0)
        } else {
            labelled_text(ui, l.t("HTTP path", "Chemin HTTP"), &mut f.warehouse, 330.0).on_hover_text(l.t(
                "The SQL warehouse's HTTP path: /sql/1.0/warehouses/<id>",
                "Le chemin HTTP de l'entrepôt SQL : /sql/1.0/warehouses/<id>",
            ))
        };
        if enter(ui, &r) {
            acts.push(Act::Connect);
        }
    }
    if snow {
        labelled_text(ui, l.t("Role", "Rôle"), &mut f.role, 200.0)
            .on_hover_text(l.t("Optional", "Facultatif"));
    }
    let label = if snow || kusto {
        l.t("Database", "Base de données")
    } else {
        l.t("Catalog", "Catalogue")
    };
    labelled_text(ui, label, &mut f.database, 200.0).on_hover_text(l.t(
        "Optional: list only this one",
        "Facultatif : ne lister que celui-ci",
    ));
    ui.add_space(6.0);
    let r = ui
        .horizontal(|ui| {
            let r = ui.add_sized(
                [110.0, 20.0],
                egui::Label::new(l.t("Access token", "Jeton d'accès")),
            );
            ui.add(
                crate::text_box::TextEdit::singleline(&mut f.token.0)
                    .password(true)
                    .char_limit(16 * 1024)
                    .desired_width(330.0),
            )
            .labelled_by(r.id)
        })
        .inner;
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    let note = if kusto {
        l.t(
            "A Microsoft Entra access token for the cluster, used as given until it expires. Kept in memory for this session only, never in the file. Empty: the token entered before for this cluster, else the cluster's sign-in below, else BICRAFT_KUSTO_TOKEN.",
            "Un jeton d'accès Microsoft Entra pour le cluster, utilisé tel quel jusqu'à son expiration. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi pour ce cluster, sinon la session ouverte pour le cluster ci-dessous, sinon BICRAFT_KUSTO_TOKEN.",
        )
    } else if snow {
        l.t(
            "A programmatic access token. Kept in memory for this session only, never in the file. Empty: the token entered before for this server, else BICRAFT_SNOWFLAKE_TOKEN or the file BICRAFT_SNOWFLAKE_TOKEN_FILE names. Key pair, OAuth and password sign-in are not supported.",
            "Un jeton d'accès programmatique. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi pour ce serveur, sinon BICRAFT_SNOWFLAKE_TOKEN ou le fichier que nomme BICRAFT_SNOWFLAKE_TOKEN_FILE. Les connexions par paire de clés, OAuth et mot de passe ne sont pas prises en charge.",
        )
    } else {
        l.t(
            "A personal access token. Kept in memory for this session only, never in the file. Empty: the token entered before for this server, else BICRAFT_DATABRICKS_TOKEN. Browser sign-in (OAuth) is not supported.",
            "Un jeton d'accès personnel. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi pour ce serveur, sinon BICRAFT_DATABRICKS_TOKEN. La connexion par le navigateur (OAuth) n'est pas prise en charge.",
        )
    };
    ui.label(RichText::new(note).color(t.text_dim));
}

/// Dataverse: the environment's domain; Microsoft Entra sign-in only, so no token field.
fn dataverse_fields(ui: &mut Ui, f: &mut CloudForm, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let r = labelled_text(
        ui,
        l.t("Environment domain", "Domaine de l'environnement"),
        &mut f.server,
        330.0,
    )
    .on_hover_text(l.t(
        "<org>.crm.dynamics.com, without https:// or a trailing /",
        "<org>.crm.dynamics.com, sans https:// ni / final",
    ));
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        acts.push(Act::Connect);
    }
    ui.add_space(6.0);
    ui.label(
        RichText::new(l.t(
            "Signs in with Microsoft Entra ID only (no SQL Server or Windows login, no token typed here): sign in to the environment first (Sign in with Microsoft Entra ID, below). The endpoint is read-only; a native query runs SELECT statements only.",
            "Connexion uniquement avec Microsoft Entra ID (ni identifiant SQL Server ou Windows, ni jeton saisi ici) : connectez-vous d'abord à l'environnement (Se connecter avec Microsoft Entra ID, ci-dessous). Le point de terminaison est en lecture seule ; une requête native n'exécute que des instructions SELECT.",
        ))
        .color(t.text_dim),
    );
}

/// A secret's line: its label and a password field, Enter connecting.
fn secret_field(ui: &mut Ui, label: &str, secret: &mut Secret, acts: &mut Vec<Act>) {
    let r = ui
        .horizontal(|ui| {
            let r = ui.add_sized([110.0, 20.0], egui::Label::new(label));
            ui.add(
                crate::text_box::TextEdit::singleline(&mut secret.0)
                    .password(true)
                    .char_limit(16 * 1024)
                    .desired_width(330.0),
            )
            .labelled_by(r.id)
        })
        .inner;
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        acts.push(Act::Connect);
    }
}

/// Azure Cosmos DB: the account's URL, an optional database and the account key.
fn cosmos_fields(ui: &mut Ui, f: &mut CloudForm, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let enter = |ui: &Ui, r: &egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let r = labelled_text(ui, "URL", &mut f.server, 330.0).on_hover_text(l.t(
        "The account's endpoint, from its Keys page: https://<account>.documents.azure.com:443/",
        "Le point de terminaison du compte, sur sa page Clés : https://<compte>.documents.azure.com:443/",
    ));
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    let r = labelled_text(ui, l.t("Database", "Base de données"), &mut f.database, 200.0).on_hover_text(l.t(
        "Optional: list only this database's collections",
        "Facultatif : ne lister que les collections de cette base",
    ));
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    ui.add_space(6.0);
    secret_field(ui, l.t("Account key", "Clé de compte"), &mut f.token, acts);
    ui.label(
        RichText::new(l.t(
            "A primary or secondary key of the account, read-write or read-only. Kept in memory for this session only, never in the file. Empty: the key entered before for this account, else BICRAFT_COSMOSDB_KEY. Organizational accounts and resource tokens are not supported.",
            "Une clé primaire ou secondaire du compte, en lecture-écriture ou en lecture seule. Gardée en mémoire pour cette session seulement, jamais dans le fichier. Vide : la clé déjà saisie pour ce compte, sinon BICRAFT_COSMOSDB_KEY. Les comptes professionnels et les jetons de ressource ne sont pas pris en charge.",
        ))
        .color(t.text_dim),
    );
}

/// Azure Cosmos DB v2: the account's URL and the account key (the v2 function lists every
/// database's containers).
fn cosmos_v2_fields(ui: &mut Ui, f: &mut CloudForm, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let r = labelled_text(ui, "URL", &mut f.server, 330.0).on_hover_text(l.t(
        "The account's endpoint, from its Keys page: https://<account>.documents.azure.com:443/",
        "Le point de terminaison du compte, sur sa page Clés : https://<compte>.documents.azure.com:443/",
    ));
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        acts.push(Act::Connect);
    }
    ui.add_space(6.0);
    secret_field(ui, l.t("Account key", "Clé de compte"), &mut f.token, acts);
    ui.label(
        RichText::new(l.t(
            "A primary or secondary key of the account, read-write or read-only, the same as Azure Cosmos DB's. Kept in memory for this session only, never in the file. Empty: the key entered before for this account, else BICRAFT_COSMOSDB_KEY. Organizational accounts are not supported.",
            "Une clé primaire ou secondaire du compte, en lecture-écriture ou en lecture seule, la même que pour Azure Cosmos DB. Gardée en mémoire pour cette session seulement, jamais dans le fichier. Vide : la clé déjà saisie pour ce compte, sinon BICRAFT_COSMOSDB_KEY. Les comptes professionnels ne sont pas pris en charge.",
        ))
        .color(t.text_dim),
    );
}

/// Azure Resource Graph's scopes: the value `AzureResourceGraph.Query` takes, its text.
fn graph_scopes(l: Lang) -> [(&'static str, &'static str); 4] {
    [
        ("", l.t("Default", "Par défaut")),
        ("Tenant", l.t("Tenant", "Locataire")),
        ("Subscription", l.t("Subscription", "Abonnement")),
        (
            "Management group",
            l.t("Management group", "Groupe d'administration"),
        ),
    ]
}

/// Azure Resource Graph: the query, its scope and ids, whether every record is read, and an access
/// token.
fn resource_graph_fields(ui: &mut Ui, f: &mut CloudForm, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let enter = |ui: &Ui, r: &egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    ui.horizontal_top(|ui| {
        let r = ui.add_sized([110.0, 20.0], egui::Label::new(l.t("Query", "Requête")));
        ui.add(
            crate::text_box::TextEdit::multiline(&mut f.server)
                .code_editor()
                .lock_focus(false)
                .char_limit(256 * 1024)
                .desired_rows(4)
                .desired_width(330.0),
        )
        .labelled_by(r.id)
        .on_hover_text(l.t(
            "A Resource Graph query (KQL): Resources | project name, type",
            "Une requête Resource Graph (KQL) : Resources | project name, type",
        ));
    });
    let scopes = graph_scopes(l);
    ui.horizontal(|ui| {
        let lb = ui.add_sized([110.0, 20.0], egui::Label::new(l.t("Scope", "Étendue")));
        let shown = scopes
            .iter()
            .find(|(v, _)| *v == f.role)
            .map_or(f.role.as_str(), |(_, text)| text);
        egui::ComboBox::from_id_salt("get-data-graph-scope")
            .selected_text(shown)
            .width(200.0)
            .show_ui(ui, |ui| {
                for (v, text) in scopes {
                    if ui.selectable_label(f.role == v, text).clicked() {
                        f.role = v.to_string();
                    }
                }
            })
            .response
            .labelled_by(lb.id)
            .on_hover_text(l.t(
                "Default: every subscription the account can read, or the ids given below",
                "Par défaut : tous les abonnements que le compte peut lire, ou les identifiants saisis ci-dessous",
            ));
    });
    for (label, field, hint) in [
        (
            l.t("Subscriptions", "Abonnements"),
            &mut f.warehouse,
            l.t(
                "Optional: subscription ids, comma-separated (the Subscription scope)",
                "Facultatif : identifiants d'abonnement, séparés par des virgules (étendue Abonnement)",
            ),
        ),
        (
            l.t("Management groups", "Groupes d'administration"),
            &mut f.database,
            l.t(
                "Optional: management group ids, comma-separated (the Management group scope)",
                "Facultatif : identifiants de groupe d'administration, séparés par des virgules (étendue Groupe d'administration)",
            ),
        ),
    ] {
        let r = labelled_text(ui, label, field, 330.0).on_hover_text(hint);
        if enter(ui, &r) {
            acts.push(Act::Connect);
        }
    }
    ui.checkbox(
        &mut f.all_records,
        l.t(
            "Every record (default: the first 1,000)",
            "Tous les enregistrements (par défaut : les 1 000 premiers)",
        ),
    );
    ui.add_space(6.0);
    secret_field(ui, l.t("Access token", "Jeton d'accès"), &mut f.token, acts);
    ui.label(
        RichText::new(l.t(
            "A Microsoft Entra access token for Azure Resource Manager, used as given until it expires. Kept in memory for this session only, never in the file. Empty: the token entered before, else the sign-in below, else BICRAFT_RESOURCE_GRAPH_TOKEN.",
            "Un jeton d'accès Microsoft Entra pour Azure Resource Manager, utilisé tel quel jusqu'à son expiration. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi, sinon la session ouverte ci-dessous, sinon BICRAFT_RESOURCE_GRAPH_TOKEN.",
        ))
        .color(t.text_dim),
    );
}

/// Common Data Service (legacy): the environment's URL; Business Central: the environment and
/// an optional company. Both sign in with Microsoft Entra ID only, so no token field.
fn dynamics_fields(ui: &mut Ui, f: &mut CloudForm, source: Source, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let enter = |ui: &Ui, r: &egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let sign_in = if source == Source::DataverseLegacy {
        let r = labelled_text(
            ui,
            l.t("Environment URL", "URL de l'environnement"),
            &mut f.server,
            330.0,
        )
        .on_hover_text(l.t(
            "https://<org>.crm.dynamics.com/",
            "https://<org>.crm.dynamics.com/",
        ));
        if enter(ui, &r) {
            acts.push(Act::Connect);
        }
        l.t(
            "Signs in with Microsoft Entra ID only (no token typed here): sign in to the environment's URL first (Sign in with Microsoft Entra ID, below).",
            "Connexion uniquement avec Microsoft Entra ID (aucun jeton saisi ici) : connectez-vous d'abord à l'URL de l'environnement (Se connecter avec Microsoft Entra ID, ci-dessous).",
        )
    } else {
        let r =
            labelled_text(ui, l.t("Environment", "Environnement"), &mut f.server, 260.0).on_hover_text(l.t(
                "The environment's name: Production, or a sandbox's name",
                "Le nom de l'environnement : Production, ou celui d'un bac à sable",
            ));
        if enter(ui, &r) {
            acts.push(Act::Connect);
        }
        let r = labelled_text(ui, l.t("Company", "Société"), &mut f.database, 260.0).on_hover_text(l.t(
            "Optional: one company's name; empty: every company",
            "Facultatif : le nom d'une société ; vide : toutes les sociétés",
        ));
        if enter(ui, &r) {
            acts.push(Act::Connect);
        }
        l.t(
            "Signs in with Microsoft Entra ID only (no token typed here): sign in to https://api.businesscentral.dynamics.com/ first (Sign in with Microsoft Entra ID, below). Listing the environments is not supported: type one.",
            "Connexion uniquement avec Microsoft Entra ID (aucun jeton saisi ici) : connectez-vous d'abord à https://api.businesscentral.dynamics.com/ (Se connecter avec Microsoft Entra ID, ci-dessous). La liste des environnements n'est pas prise en charge : saisissez-en un.",
        )
    };
    ui.add_space(6.0);
    ui.label(RichText::new(sign_in).color(t.text_dim));
}

/// Salesforce: an optional login URL and API version, and an access token.
fn salesforce_fields(ui: &mut Ui, f: &mut CloudForm, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let enter = |ui: &Ui, r: &egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let r = labelled_text(ui, l.t("Login URL", "URL de connexion"), &mut f.server, 330.0).on_hover_text(l.t(
        "Optional: https://test.salesforce.com for a sandbox, or your domain's https://<domain>.my.salesforce.com; empty: https://login.salesforce.com",
        "Facultatif : https://test.salesforce.com pour un bac à sable, ou l'adresse https://<domaine>.my.salesforce.com de votre domaine ; vide : https://login.salesforce.com",
    ));
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    let r = labelled_text(
        ui,
        l.t("API version", "Version de l'API"),
        &mut f.warehouse,
        120.0,
    )
    .on_hover_text(l.t(
        "Optional: such as 58.0; empty: 29.0",
        "Facultatif : par exemple 58.0 ; vide : 29.0",
    ));
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    ui.add_space(6.0);
    let r = ui
        .horizontal(|ui| {
            let r = ui.add_sized(
                [110.0, 20.0],
                egui::Label::new(l.t("Access token", "Jeton d'accès")),
            );
            ui.add(
                crate::text_box::TextEdit::singleline(&mut f.token.0)
                    .password(true)
                    .char_limit(8 * 1024)
                    .desired_width(330.0),
            )
            .labelled_by(r.id)
        })
        .inner;
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    ui.label(
        RichText::new(l.t(
            "Optional: an OAuth access token, kept in memory for this session only, never in the file. Empty: the token entered before, else the org's sign-in (Sign in to a data source, in the command palette), else BICRAFT_SALESFORCE_TOKEN.",
            "Facultatif : un jeton d'accès OAuth, gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi, sinon la session ouverte pour l'organisation (Se connecter à une source de données, dans la palette de commandes), sinon BICRAFT_SALESFORCE_TOKEN.",
        ))
        .color(t.text_dim),
    );
}

/// Google BigQuery: an optional billing project and project, and an access token.
fn bigquery_fields(ui: &mut Ui, f: &mut CloudForm, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let enter = |ui: &Ui, r: &egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let r = labelled_text(
        ui,
        l.t("Billing project", "Projet de facturation"),
        &mut f.warehouse,
        260.0,
    )
    .on_hover_text(l.t(
        "Optional: the project whose jobs run the queries; empty: the first project listed",
        "Facultatif : le projet dont les tâches exécutent les requêtes ; vide : le premier projet listé",
    ));
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    let r = labelled_text(ui, l.t("Project", "Projet"), &mut f.database, 260.0).on_hover_text(l.t(
        "Optional: list only this one",
        "Facultatif : ne lister que celui-ci",
    ));
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    ui.add_space(6.0);
    let r = ui
        .horizontal(|ui| {
            let r = ui.add_sized(
                [110.0, 20.0],
                egui::Label::new(l.t("Access token", "Jeton d'accès")),
            );
            ui.add(
                crate::text_box::TextEdit::singleline(&mut f.token.0)
                    .password(true)
                    .char_limit(8 * 1024)
                    .desired_width(330.0),
            )
            .labelled_by(r.id)
        })
        .inner;
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    ui.label(
        RichText::new(l.t(
            "An OAuth access token. Kept in memory for this session only, never in the file. Empty: the token entered before, else BICRAFT_BIGQUERY_TOKEN. Browser sign-in and service-account keys are not supported.",
            "Un jeton d'accès OAuth. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi, sinon BICRAFT_BIGQUERY_TOKEN. La connexion par le navigateur et les clés de compte de service ne sont pas prises en charge.",
        ))
        .color(t.text_dim),
    );
}

/// Google Sheets: the spreadsheet's URL and an access token.
fn google_sheets_fields(ui: &mut Ui, f: &mut CloudForm, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let enter = |ui: &Ui, r: &egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let r = labelled_text(
        ui,
        l.t("Spreadsheet URL", "URL de la feuille de calcul"),
        &mut f.server,
        330.0,
    )
    .on_hover_text("https://docs.google.com/spreadsheets/d/…");
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    ui.add_space(6.0);
    let r = ui
        .horizontal(|ui| {
            let r = ui.add_sized(
                [110.0, 20.0],
                egui::Label::new(l.t("Access token", "Jeton d'accès")),
            );
            ui.add(
                crate::text_box::TextEdit::singleline(&mut f.token.0)
                    .password(true)
                    .char_limit(8 * 1024)
                    .desired_width(330.0),
            )
            .labelled_by(r.id)
        })
        .inner;
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    ui.label(
        RichText::new(l.t(
            "A Google OAuth access token with a Drive read scope. Kept in memory for this session only, never in the file. Empty: the token entered before, else BICRAFT_GOOGLE_SHEETS_TOKEN. Browser sign-in is not supported.",
            "Un jeton d'accès OAuth Google avec un droit de lecture Drive. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi, sinon BICRAFT_GOOGLE_SHEETS_TOKEN. La connexion par le navigateur n'est pas prise en charge.",
        ))
        .color(t.text_dim),
    );
}

/// Google Analytics: an optional property id, the API names of its dimensions and measures, and an
/// access token.
fn google_analytics_fields(ui: &mut Ui, f: &mut CloudForm, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let enter = |ui: &Ui, r: &egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    for (label, field, hint) in [
        (
            l.t("Property", "Propriété"),
            &mut f.server,
            l.t(
                "Optional: a property's id; empty: list the accounts' properties",
                "Facultatif : l'identifiant d'une propriété ; vide : lister les propriétés des comptes",
            ),
        ),
        (
            l.t("Dimensions", "Dimensions"),
            &mut f.warehouse,
            l.t(
                "Optional: API names, comma-separated (date, country, …)",
                "Facultatif : noms d'API, séparés par des virgules (date, country, …)",
            ),
        ),
        (
            l.t("Measures", "Mesures"),
            &mut f.database,
            l.t(
                "Optional: API names, comma-separated (activeUsers, sessions, …)",
                "Facultatif : noms d'API, séparés par des virgules (activeUsers, sessions, …)",
            ),
        ),
    ] {
        let r = labelled_text(ui, label, field, 330.0).on_hover_text(hint);
        if enter(ui, &r) {
            acts.push(Act::Connect);
        }
    }
    ui.add_space(6.0);
    let r = ui
        .horizontal(|ui| {
            let r = ui.add_sized(
                [110.0, 20.0],
                egui::Label::new(l.t("Access token", "Jeton d'accès")),
            );
            ui.add(
                crate::text_box::TextEdit::singleline(&mut f.token.0)
                    .password(true)
                    .char_limit(8 * 1024)
                    .desired_width(330.0),
            )
            .labelled_by(r.id)
        })
        .inner;
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    ui.label(
        RichText::new(l.t(
            "A Google OAuth access token with the analytics.readonly scope. Kept in memory for this session only, never in the file. Empty: the token entered before, else BICRAFT_GOOGLE_ANALYTICS_TOKEN. Browser sign-in is not supported.",
            "Un jeton d'accès OAuth Google avec le droit analytics.readonly. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi, sinon BICRAFT_GOOGLE_ANALYTICS_TOKEN. La connexion par le navigateur n'est pas prise en charge.",
        ))
        .color(t.text_dim),
    );
}

/// Azure Blob Storage (an account's name or URL, an optional container) or Azure Data Lake Storage
/// Gen2 (a folder's URL), then the credential: an account key, an organizational account (a
/// token typed here, else the account's sign-in) or anonymous access.
fn storage_fields(
    ui: &mut Ui,
    f: &mut StorageForm,
    source: Source,
    l: Lang,
    t: &Tokens,
    acts: &mut Vec<Act>,
) {
    let enter = |ui: &Ui, r: &egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let offered = StorageAuth::offered(source);
    if !offered.contains(&f.auth) {
        f.auth = offered.first().copied().unwrap_or_default();
    }
    let r = if source == Source::AzureDataLake {
        labelled_text(ui, "URL", &mut f.account, 330.0).on_hover_text(l.t(
            "https://<account>.dfs.core.windows.net/<filesystem>[/<folder>]",
            "https://<compte>.dfs.core.windows.net/<système de fichiers>[/<dossier>]",
        ))
    } else {
        labelled_text(
            ui,
            l.t("Account name or URL", "Nom ou URL du compte"),
            &mut f.account,
            330.0,
        )
        .on_hover_text(if source == Source::AzureTable {
            l.t(
                "<account>, or https://<account>.table.core.windows.net, without a table's name",
                "<compte>, ou https://<compte>.table.core.windows.net, sans nom de table",
            )
        } else {
            l.t(
                "<account>, or https://<account>.blob.core.windows.net",
                "<compte>, ou https://<compte>.blob.core.windows.net",
            )
        })
    };
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    if matches!(source, Source::AzureBlob | Source::AzureHdInsight) {
        let r = labelled_text(ui, l.t("Container", "Conteneur"), &mut f.container, 200.0).on_hover_text(l.t(
            "Optional: list this container's files and its CSV files appended",
            "Facultatif : lister les fichiers de ce conteneur et ses fichiers CSV ajoutés",
        ));
        if enter(ui, &r) {
            acts.push(Act::Connect);
        }
    }
    ui.add_space(6.0);
    ui.label(RichText::new(l.t("Credentials", "Informations d'identification")).font(theme::bold(13.0)));
    ui.horizontal(|ui| {
        let r = ui.add_sized(
            [110.0, 20.0],
            egui::Label::new(l.t("Authentication", "Authentification")),
        );
        egui::ComboBox::from_id_salt("bicraft-get-data-storage-auth")
            .selected_text(f.auth.text(l))
            .width(330.0)
            .show_ui(ui, |ui| {
                for m in offered {
                    ui.selectable_value(&mut f.auth, *m, m.text(l));
                }
            })
            .response
            .labelled_by(r.id);
    });
    let label = match f.auth {
        StorageAuth::Key => Some(l.t("Account key", "Clé de compte")),
        StorageAuth::Organizational => Some(l.t("Access token", "Jeton d'accès")),
        StorageAuth::Sas => Some(l.t("SAS token", "Jeton SAS")),
        StorageAuth::Anonymous => None,
    };
    if let Some(label) = label {
        let r = ui
            .horizontal(|ui| {
                let r = ui.add_sized([110.0, 20.0], egui::Label::new(label));
                ui.add(
                    crate::text_box::TextEdit::singleline(&mut f.secret.0)
                        .password(true)
                        .char_limit(16 * 1024)
                        .desired_width(330.0),
                )
                .labelled_by(r.id)
            })
            .inner;
        if enter(ui, &r) {
            acts.push(Act::Connect);
        }
    }
    let note = match f.auth {
        StorageAuth::Key => l.t(
            "The storage account's access key; each request is signed with it, the key itself is never sent. Kept in memory for this session only, never in the file. Empty: the credential entered before for this account, else its sign-in, else BICRAFT_AZURE_STORAGE_KEY or BICRAFT_AZURE_STORAGE_TOKEN.",
            "La clé d'accès du compte de stockage ; chaque requête est signée avec elle, la clé elle-même n'est jamais envoyée. Gardée en mémoire pour cette session seulement, jamais dans le fichier. Vide : les informations d'identification déjà saisies pour ce compte, sinon sa session, sinon BICRAFT_AZURE_STORAGE_KEY ou BICRAFT_AZURE_STORAGE_TOKEN.",
        ),
        StorageAuth::Organizational => l.t(
            "A Microsoft Entra access token for Azure Storage, used as given until it expires. Empty: the account's sign-in (Sign in with Microsoft Entra ID, below). Kept in memory for this session only, never in the file.",
            "Un jeton d'accès Microsoft Entra pour Azure Storage, utilisé tel quel jusqu'à son expiration. Vide : la session ouverte pour le compte (Se connecter avec Microsoft Entra ID, ci-dessous). Gardé en mémoire pour cette session seulement, jamais dans le fichier.",
        ),
        StorageAuth::Sas => l.t(
            "The shared access signature's token (sv=…&sig=…), with or without its leading ?: it is added to each request's address, which is always HTTPS. Kept in memory for this session only, never in the file. Empty: the credential entered before for this account.",
            "Le jeton de la signature d'accès partagé (sv=…&sig=…), avec ou sans son ? initial : il est ajouté à l'adresse de chaque requête, toujours en HTTPS. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : les informations d'identification déjà saisies pour ce compte.",
        ),
        StorageAuth::Anonymous => l.t(
            "Anonymous: requests carry no credential (public containers only).",
            "Anonyme : les requêtes ne portent aucune information d'identification (conteneurs publics seulement).",
        ),
    };
    ui.label(RichText::new(note).color(t.text_dim));
}

/// ODBC (a connection string, an optional SQL statement), Dynamics NAV (the OData URL, a company),
/// both with a Basic credential; or a Python or R script and the allowance to run it.
fn other_fields(ui: &mut Ui, f: &mut OtherForm, source: Source, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let enter = |ui: &Ui, r: &egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if source.is_script() {
        script_fields(ui, f, source, l, t);
        return;
    }
    match source {
        Source::OleDb => return oledb_fields(ui, f, l, t, acts),
        Source::ActiveDirectory => return active_directory_fields(ui, f, l, t, acts),
        Source::AmazonS3 => return amazon_s3_fields(ui, f, l, t, acts),
        _ => {}
    }
    let note = if source == Source::Odbc {
        let hint = l.t(
            "driver={…};server=…;database=…, without a user name or password",
            "driver={…};server=…;database=…, sans nom d'utilisateur ni mot de passe",
        );
        connection_fields(ui, f, hint, l, acts);
        l.t(
            "The database's user name and password, kept as the sign-in of the connector BIcraft reads the driver's database with, in memory for this session only, never in the file. Empty: the sign-in entered before for that server, else the connector's environment variables. Snowflake's and Databricks' drivers sign in with a token, typed in their own entries.",
            "Le nom d'utilisateur et le mot de passe de la base, gardés comme connexion du connecteur par lequel BIcraft lit la base du pilote, en mémoire pour cette session seulement, jamais dans le fichier. Vide : la connexion déjà saisie pour ce serveur, sinon les variables d'environnement du connecteur. Les pilotes Snowflake et Databricks se connectent avec un jeton, saisi dans leurs propres entrées.",
        )
    } else {
        let r = labelled_text(ui, "URL", &mut f.url, 330.0).on_hover_text(l.t(
            "The server instance's OData V4 URL: https://<server>:<port>/<instance>/ODataV4/",
            "L'URL OData V4 de l'instance de serveur : https://<serveur>:<port>/<instance>/ODataV4/",
        ));
        if enter(ui, &r) {
            acts.push(Act::Connect);
        }
        let r = labelled_text(ui, l.t("Company", "Société"), &mut f.company, 260.0)
            .on_hover_text(l.t("The company's name", "Le nom de la société"));
        if enter(ui, &r) {
            acts.push(Act::Connect);
        }
        l.t(
            "A user name and a password or web service access key, kept in memory for this session only, never in the file. Empty: the credential entered before for this URL.",
            "Un nom d'utilisateur et un mot de passe ou une clé d'accès au service web, gardés en mémoire pour cette session seulement, jamais dans le fichier. Vide : les informations déjà saisies pour cette URL.",
        )
    };
    ui.add_space(6.0);
    ui.label(RichText::new(l.t("Credentials", "Informations d'identification")).font(theme::bold(13.0)));
    if basic_fields(ui, &mut f.user, &mut f.password, l) {
        acts.push(Act::Connect);
    }
    ui.label(RichText::new(note).color(t.text_dim));
}

/// A connection string and an optional SQL statement (ODBC's and OLE DB's).
fn connection_fields(ui: &mut Ui, f: &mut OtherForm, hint: &str, l: Lang, acts: &mut Vec<Act>) {
    let r = labelled_text(
        ui,
        l.t("Connection string", "Chaîne de connexion"),
        &mut f.connection_string,
        330.0,
    )
    .on_hover_text(hint);
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        acts.push(Act::Connect);
    }
    ui.horizontal_top(|ui| {
        let r = ui.add_sized(
            [110.0, 20.0],
            egui::Label::new(l.t("SQL statement", "Instruction SQL")),
        );
        ui.add(
            crate::text_box::TextEdit::multiline(&mut f.query)
                .char_limit(256 * 1024)
                .desired_rows(3)
                .desired_width(330.0)
                .hint_text(l.t("Optional", "Facultatif")),
        )
        .labelled_by(r.id);
    });
}

/// OLE DB: a connection string and an optional SQL statement; the sign-in is the mapped
/// connector's, so no credential is typed here.
fn oledb_fields(ui: &mut Ui, f: &mut OtherForm, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let hint = l.t(
        "Provider=MSOLEDBSQL;Data Source=…;Initial Catalog=…, without a user name or password",
        "Provider=MSOLEDBSQL;Data Source=…;Initial Catalog=…, sans nom d'utilisateur ni mot de passe",
    );
    connection_fields(ui, f, hint, l, acts);
    ui.add_space(6.0);
    ui.label(
        RichText::new(l.t(
            "Signs in with the credential of the connector BIcraft reads the provider's database with: for a SQL Server provider, the login entered in the SQL Server database entry or in Data source settings for that server, else BICRAFT_SQLSERVER_USER and BICRAFT_SQLSERVER_PASSWORD. No credential is typed here.",
            "La connexion se fait avec les informations du connecteur par lequel BIcraft lit la base du fournisseur : pour un fournisseur SQL Server, les informations d'identification saisies dans l'entrée Base de données SQL Server ou dans Paramètres de source de données pour ce serveur, sinon BICRAFT_SQLSERVER_USER et BICRAFT_SQLSERVER_PASSWORD. Aucune information d'identification n'est saisie ici.",
        ))
        .color(t.text_dim),
    );
}

/// Active Directory: the forest root domain, then an alternate credential (a user name and
/// password, sent inside TLS only).
fn active_directory_fields(ui: &mut Ui, f: &mut OtherForm, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let r = labelled_text(ui, l.t("Domain", "Domaine"), &mut f.url, 330.0).on_hover_text(l.t(
        "The forest root domain (contoso.com), or host:port",
        "Le domaine racine de la forêt (contoso.com), ou hôte:port",
    ));
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        acts.push(Act::Connect);
    }
    ui.add_space(6.0);
    ui.label(
        RichText::new(l.t("Alternate credentials", "Autres informations d'identification"))
            .font(theme::bold(13.0)),
    );
    if basic_fields(ui, &mut f.user, &mut f.password, l) {
        acts.push(Act::Connect);
    }
    ui.label(
        RichText::new(l.t(
            "A user name (user@domain or DOMAIN\\user) and its password, sent only inside TLS. Kept in memory for this session only, never in the file. Empty: the credential entered before for this domain, else BICRAFT_ACTIVEDIRECTORY_USER and BICRAFT_ACTIVEDIRECTORY_PASSWORD. Windows sign-in as the current user is not supported.",
            "Un nom d'utilisateur (utilisateur@domaine ou DOMAINE\\utilisateur) et son mot de passe, envoyés uniquement dans TLS. Gardés en mémoire pour cette session seulement, jamais dans le fichier. Vide : les informations déjà saisies pour ce domaine, sinon BICRAFT_ACTIVEDIRECTORY_USER et BICRAFT_ACTIVEDIRECTORY_PASSWORD. La connexion Windows en tant qu'utilisateur actuel n'est pas prise en charge.",
        ))
        .color(t.text_dim),
    );
}

/// Amazon S3: an optional bucket or folder URL, then the access key (its id, secret and an
/// optional session token).
fn amazon_s3_fields(ui: &mut Ui, f: &mut OtherForm, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let enter = |ui: &Ui, r: &egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let r = labelled_text(ui, "URL", &mut f.url, 330.0).on_hover_text(l.t(
        "Optional: a bucket or folder, https://<bucket>.s3.<region>.amazonaws.com/<folder>/; empty lists the access key's buckets",
        "Facultatif : un compartiment ou un dossier, https://<compartiment>.s3.<région>.amazonaws.com/<dossier>/ ; vide, les compartiments de la clé d'accès sont listés",
    ));
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    ui.add_space(6.0);
    ui.label(RichText::new(l.t("Access key", "Clé d'accès")).font(theme::bold(13.0)));
    let r = labelled_text(ui, l.t("Access key ID", "ID de clé d'accès"), &mut f.user, 260.0);
    if enter(ui, &r) {
        acts.push(Act::Connect);
    }
    secret_field(
        ui,
        l.t("Secret access key", "Clé d'accès secrète"),
        &mut f.password,
        acts,
    );
    secret_field(
        ui,
        l.t("Session token", "Jeton de session"),
        &mut f.session_token,
        acts,
    );
    ui.label(
        RichText::new(l.t(
            "An AWS access key; the session token only for temporary credentials. Kept in memory for this session only, never in the file. Empty: the key entered before for this bucket, else BICRAFT_AMAZON_S3_ACCESS_KEY_ID, BICRAFT_AMAZON_S3_SECRET_ACCESS_KEY and BICRAFT_AMAZON_S3_SESSION_TOKEN. Signing in with a role (ARN) is not supported.",
            "Une clé d'accès AWS ; le jeton de session seulement pour des informations d'identification temporaires. Gardée en mémoire pour cette session seulement, jamais dans le fichier. Vide : la clé déjà saisie pour ce compartiment, sinon BICRAFT_AMAZON_S3_ACCESS_KEY_ID, BICRAFT_AMAZON_S3_SECRET_ACCESS_KEY et BICRAFT_AMAZON_S3_SESSION_TOKEN. La connexion par un rôle (ARN) n'est pas prise en charge.",
        ))
        .color(t.text_dim),
    );
}

/// A labelled line of a [`ServiceForm`], Enter connecting.
fn service_line(ui: &mut Ui, label: &str, value: &mut String, width: f32, hint: &str, acts: &mut Vec<Act>) {
    let r = labelled_text(ui, label, value, width).on_hover_text(hint);
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        acts.push(Act::Connect);
    }
}

/// An AWS access key's fields (Amazon Athena's, OpenSearch's): its id, its secret and an optional
/// session token.
fn aws_key_fields(ui: &mut Ui, f: &mut ServiceForm, l: Lang, acts: &mut Vec<Act>) {
    service_line(
        ui,
        l.t("Access key ID", "ID de clé d'accès"),
        &mut f.user,
        260.0,
        "AKIA…",
        acts,
    );
    secret_field(
        ui,
        l.t("Secret access key", "Clé d'accès secrète"),
        &mut f.secret,
        acts,
    );
    secret_field(
        ui,
        l.t("Session token", "Jeton de session"),
        &mut f.session_token,
        acts,
    );
}

/// A SQL database in Fabric (a workspace and a database id) or a SQL analytics endpoint (a
/// workspace, an item and its type), signed in with Microsoft Entra ID; a OneLake folder (its
/// path, an optional access token); an Amazon Athena DSN (an optional access key); a Delta
/// Sharing server (its URL, an optional share, a bearer token); an OpenSearch cluster (its server,
/// port and encryption, then anonymous, Basic or an AWS access key); an Elasticsearch cluster (its
/// URL, then anonymous or Basic); a FHIR server (its base URL, an optional search query, an
/// organizational account's access token); the Intune Data Warehouse (its feed URL, the days of
/// history, an organizational account's access token); Azure Cost Management (its scope, scope
/// value, months and dates); Outlook Calendar (its two options); an AtScale or Analysis Services
/// endpoint (its URL, Analysis Services' optional database, then a user name and password, a token
/// or anonymous access).
fn service_fields(
    ui: &mut Ui,
    f: &mut ServiceForm,
    source: Source,
    l: Lang,
    t: &Tokens,
    acts: &mut Vec<Act>,
) {
    let heading = |ui: &mut Ui, text: &str| {
        ui.add_space(6.0);
        ui.label(RichText::new(text).font(theme::bold(13.0)));
    };
    let note = match source {
        Source::FabricSql | Source::FabricSqlAnalytics => {
            service_line(
                ui,
                l.t("Workspace ID", "ID de l'espace de travail"),
                &mut f.workspace,
                330.0,
                l.t(
                    "The workspace's id (a GUID), as its address in Fabric shows it: …/groups/<workspace id>/…",
                    "L'ID de l'espace de travail (un GUID), tel que le montre son adresse dans Fabric : …/groups/<ID de l'espace de travail>/…",
                ),
                acts,
            );
            if source == Source::FabricSql {
                service_line(
                    ui,
                    l.t("SQL database ID", "ID de la base de données SQL"),
                    &mut f.item,
                    330.0,
                    l.t(
                        "The SQL database's id (a GUID), as its address in Fabric shows it",
                        "L'ID de la base de données SQL (un GUID), tel que le montre son adresse dans Fabric",
                    ),
                    acts,
                );
            } else {
                service_line(
                    ui,
                    l.t("Item name", "Nom de l'élément"),
                    &mut f.item,
                    330.0,
                    l.t(
                        "The lakehouse's or warehouse's name in the workspace",
                        "Le nom du lakehouse ou de l'entrepôt dans l'espace de travail",
                    ),
                    acts,
                );
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [110.0, 20.0],
                        egui::Label::new(l.t("Item type", "Type d'élément")),
                    );
                    ui.radio_value(&mut f.warehouse, false, "Lakehouse");
                    ui.radio_value(&mut f.warehouse, true, l.t("Warehouse", "Entrepôt"));
                });
            }
            l.t(
                "Signs in with Microsoft Entra ID only (no SQL Server login, no token typed here): sign in to api.fabric.microsoft.com, which lists the workspace's items, and to fabric.microsoft.com, which reads them, first (Sign in with Microsoft Entra ID, below).",
                "Connexion uniquement avec Microsoft Entra ID (ni identifiant SQL Server, ni jeton saisi ici) : connectez-vous d'abord à api.fabric.microsoft.com, qui liste les éléments de l'espace de travail, et à fabric.microsoft.com, qui les lit (Se connecter avec Microsoft Entra ID, ci-dessous).",
            )
        }
        Source::OneLake => {
            service_line(
                ui,
                l.t("Path", "Chemin"),
                &mut f.location,
                330.0,
                l.t(
                    "/<workspace>/<item>.Lakehouse/Files[/<folder>…], by names (the item with its type) or by ids",
                    "/<espace de travail>/<élément>.Lakehouse/Files[/<dossier>…], par noms (l'élément avec son type) ou par ID",
                ),
                acts,
            );
            heading(ui, "Microsoft Entra ID");
            secret_field(ui, l.t("Access token", "Jeton d'accès"), &mut f.secret, acts);
            l.t(
                "A Microsoft Entra access token for Azure Storage (https://storage.azure.com), used as given until it expires. Kept in memory for this session only, never in the file. Empty: the token entered before for OneLake, else its sign-in below (the Azure Storage account onelake's), else BICRAFT_AZURE_STORAGE_TOKEN. An account key, a shared access signature or anonymous access is not accepted.",
                "Un jeton d'accès Microsoft Entra pour Azure Storage (https://storage.azure.com), utilisé tel quel jusqu'à son expiration. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi pour OneLake, sinon sa session ci-dessous (celle du compte Azure Storage onelake), sinon BICRAFT_AZURE_STORAGE_TOKEN. Une clé de compte, une signature d'accès partagé ou un accès anonyme n'est pas accepté.",
            )
        }
        Source::AmazonAthena => {
            service_line(
                ui,
                "DSN",
                &mut f.location,
                330.0,
                l.t(
                    "The name of an Amazon Athena ODBC data source; its settings (AwsRegion, Workgroup, S3OutputLocation, UID, PWD) are read from odbc.ini (the registry on Windows), or the file BICRAFT_AMAZON_ATHENA_ODBC_INI names",
                    "Le nom d'une source de données ODBC Amazon Athena ; ses réglages (AwsRegion, Workgroup, S3OutputLocation, UID, PWD) sont lus dans odbc.ini (le registre sous Windows), ou dans le fichier que nomme BICRAFT_AMAZON_ATHENA_ODBC_INI",
                ),
                acts,
            );
            heading(ui, l.t("Access key", "Clé d'accès"));
            aws_key_fields(ui, f, l, acts);
            l.t(
                "An AWS access key that signs Athena's requests in place of the DSN's own; the session token only for temporary credentials. Kept in memory for this session only, never in the file. Empty: the key entered before for this DSN, else BICRAFT_AMAZON_ATHENA_ACCESS_KEY_ID, BICRAFT_AMAZON_ATHENA_SECRET_ACCESS_KEY and BICRAFT_AMAZON_ATHENA_SESSION_TOKEN, else the DSN's UID and PWD. Signing in with a role or with Microsoft Entra ID is not supported.",
                "Une clé d'accès AWS qui signe les requêtes d'Athena à la place de celle du DSN ; le jeton de session seulement pour des informations d'identification temporaires. Gardée en mémoire pour cette session seulement, jamais dans le fichier. Vide : la clé déjà saisie pour ce DSN, sinon BICRAFT_AMAZON_ATHENA_ACCESS_KEY_ID, BICRAFT_AMAZON_ATHENA_SECRET_ACCESS_KEY et BICRAFT_AMAZON_ATHENA_SESSION_TOKEN, sinon l'UID et le PWD du DSN. La connexion par un rôle ou par Microsoft Entra ID n'est pas prise en charge.",
            )
        }
        Source::DeltaSharing => {
            service_line(
                ui,
                "URL",
                &mut f.location,
                330.0,
                l.t(
                    "The sharing server's address: the endpoint of the provider's profile file",
                    "L'adresse du serveur de partage : l'endpoint du fichier de profil du fournisseur",
                ),
                acts,
            );
            service_line(
                ui,
                l.t("Share", "Partage"),
                &mut f.share,
                260.0,
                l.t(
                    "Optional: one share; empty lists every share",
                    "Facultatif : un partage ; vide, tous les partages sont listés",
                ),
                acts,
            );
            heading(ui, l.t("Credentials", "Informations d'identification"));
            secret_field(ui, l.t("Bearer token", "Jeton du porteur"), &mut f.secret, acts);
            l.t(
                "The bearer token of the provider's profile file (bearerToken), sent to the sharing server only. Kept in memory for this session only, never in the file. Empty: the token entered before for this server, else BICRAFT_DELTA_SHARING_TOKEN, else the profile file BICRAFT_DELTA_SHARING_PROFILE names. Signing in with OpenID Connect is not supported.",
                "Le jeton du porteur du fichier de profil du fournisseur (bearerToken), envoyé au seul serveur de partage. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi pour ce serveur, sinon BICRAFT_DELTA_SHARING_TOKEN, sinon le fichier de profil que nomme BICRAFT_DELTA_SHARING_PROFILE. La connexion par OpenID Connect n'est pas prise en charge.",
            )
        }
        Source::Elasticsearch => {
            service_line(
                ui,
                "URL",
                &mut f.location,
                330.0,
                l.t(
                    "The cluster's address: https:// or http://, a host and an optional port (the scheme's by default), no path",
                    "L'adresse du cluster : https:// ou http://, un hôte et un port facultatif (celui du schéma par défaut), sans chemin",
                ),
                acts,
            );
            service_line(
                ui,
                l.t("Key column name", "Nom de la colonne clé"),
                &mut f.key_column,
                260.0,
                l.t(
                    "Optional: the name of a column, added first, that holds each document's identifier (_id); the rows are then read through the search API. Empty: the identifiers are not read.",
                    "Facultatif : le nom d'une colonne, ajoutée en premier, qui contient l'identifiant de chaque document (_id) ; les lignes sont alors lues par l'API de recherche. Vide : les identifiants ne sont pas lus.",
                ),
                acts,
            );
            heading(ui, l.t("Credentials", "Informations d'identification"));
            // Learn lists anonymous and Basic for this connector, no AWS key
            if f.auth == SearchAuth::Aws {
                f.auth = SearchAuth::Anonymous;
            }
            search_auth(ui, &mut f.auth, &[SearchAuth::Anonymous, SearchAuth::Basic], l);
            if f.auth == SearchAuth::Basic {
                if basic_fields(ui, &mut f.user, &mut f.secret, l) {
                    acts.push(Act::Connect);
                }
                l.t(
                    "A user name and its password, sent over HTTPS only. Kept in memory for this session only, never in the file.",
                    "Un nom d'utilisateur et son mot de passe, envoyés en HTTPS seulement. Gardés en mémoire pour cette session seulement, jamais dans le fichier.",
                )
            } else {
                l.t(
                    "Nothing is stored: the credential entered before for this cluster, else BICRAFT_ELASTICSEARCH_USER and BICRAFT_ELASTICSEARCH_PASSWORD, else no sign-in.",
                    "Rien n'est gardé : les informations déjà saisies pour ce cluster, sinon BICRAFT_ELASTICSEARCH_USER et BICRAFT_ELASTICSEARCH_PASSWORD, sinon aucune connexion.",
                )
            }
        }
        Source::Fhir => {
            service_line(
                ui,
                "URL",
                &mut f.location,
                330.0,
                l.t(
                    "The FHIR server's base URL (https://<server>/<path>), without a query",
                    "L'URL de base du serveur FHIR (https://<serveur>/<chemin>), sans requête",
                ),
                acts,
            );
            service_line(
                ui,
                l.t("Search query", "Requête de recherche"),
                &mut f.search_query,
                330.0,
                l.t(
                    "Optional: a search relative to the URL, such as Patient?gender=female; empty lists every resource type the server searches",
                    "Facultatif : une recherche relative à l'URL, comme Patient?gender=female ; vide, tous les types de ressources que cherche le serveur sont listés",
                ),
                acts,
            );
            heading(ui, l.t("Organizational account", "Compte professionnel"));
            secret_field(ui, l.t("Access token", "Jeton d'accès"), &mut f.secret, acts);
            l.t(
                "An organizational account's Microsoft Entra access token for this server (its audience the base URL), sent as a bearer token to this server only. Kept in memory for this session only, never in the file. Empty: the token entered before for this server, else its sign-in below, else anonymous access.",
                "Le jeton d'accès Microsoft Entra d'un compte professionnel pour ce serveur (son audience l'URL de base), envoyé comme jeton du porteur à ce seul serveur. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi pour ce serveur, sinon sa connexion ci-dessous, sinon un accès anonyme.",
            )
        }
        Source::BigQueryEntra => {
            service_line(
                ui,
                l.t("Billing project ID", "ID du projet de facturation"),
                &mut f.location,
                330.0,
                l.t(
                    "The Google Cloud project the queries run and are billed in (required)",
                    "Le projet Google Cloud dans lequel les requêtes s'exécutent et sont facturées (obligatoire)",
                ),
                acts,
            );
            heading(ui, l.t("Advanced options", "Options avancées"));
            service_line(
                ui,
                l.t("Audience URI", "URI d'audience"),
                &mut f.audience,
                330.0,
                l.t(
                    "Optional: //iam.googleapis.com/locations/global/workforcePools/<pool>/providers/azuread; empty: the pool powerquery-<tenant id>",
                    "Facultatif : //iam.googleapis.com/locations/global/workforcePools/<pool>/providers/azuread ; vide : le pool powerquery-<ID du locataire>",
                ),
                acts,
            );
            let mut storage = !f.no_storage_api;
            ui.checkbox(&mut storage, l.t("Use Storage API", "Utiliser l'API Storage"));
            f.no_storage_api = !storage;
            service_line(
                ui,
                l.t("Connection timeout (seconds)", "Délai de connexion (secondes)"),
                &mut f.connection_timeout,
                80.0,
                l.t("Optional: 15 by default", "Facultatif : 15 par défaut"),
                acts,
            );
            service_line(
                ui,
                l.t("Command timeout (seconds)", "Délai de la commande (secondes)"),
                &mut f.command_timeout,
                80.0,
                l.t("Optional: 600 by default", "Facultatif : 600 par défaut"),
                acts,
            );
            heading(ui, "Microsoft Entra ID");
            secret_field(ui, l.t("Access token", "Jeton d'accès"), &mut f.secret, acts);
            l.t(
                "A Microsoft Entra access token for the application your Google workforce pool trusts, exchanged for a Google token at Google's Security Token Service. Kept in memory for this session only, never in the file. Empty: the token entered before, else the sign-in below. BIcraft reads the rows through the REST API whether or not the Storage API is chosen; the option is written into the query.",
                "Un jeton d'accès Microsoft Entra pour l'application à laquelle votre pool d'identités de personnel Google fait confiance, échangé contre un jeton Google auprès du Security Token Service de Google. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi, sinon la connexion ci-dessous. BIcraft lit les lignes par l'API REST, que l'API Storage soit choisie ou non ; l'option est écrite dans la requête.",
            )
        }
        Source::Intune => {
            service_line(
                ui,
                l.t("Feed URL", "URL du flux"),
                &mut f.location,
                330.0,
                l.t(
                    "The OData feed URL the Intune admin center shows under Reports, Data warehouse (https://fef.<location>.manage.microsoft.com/…/DataWarehouseFEService?api-version=v1.0)",
                    "L'URL du flux OData que le centre d'administration Intune affiche sous Rapports, Entrepôt de données (https://fef.<emplacement>.manage.microsoft.com/…/DataWarehouseFEService?api-version=v1.0)",
                ),
                acts,
            );
            history_days(ui, &mut f.history_days, l);
            heading(ui, l.t("Organizational account", "Compte professionnel"));
            secret_field(ui, l.t("Access token", "Jeton d'accès"), &mut f.secret, acts);
            l.t(
                "An organizational account's Microsoft Entra access token for Intune (https://api.manage.microsoft.com/), sent as a bearer token to this feed only. Kept in memory for this session only, never in the file. Empty: the token entered before for this feed, else the sign-in to the feed's URL (Sign in with Microsoft Entra ID, below). The days of history apply to the collections keyed by date only.",
                "Le jeton d'accès Microsoft Entra d'un compte professionnel pour Intune (https://api.manage.microsoft.com/), envoyé comme jeton du porteur à ce seul flux. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : le jeton déjà saisi pour ce flux, sinon la session ouverte pour l'URL du flux (Se connecter avec Microsoft Entra ID, ci-dessous). Les jours d'historique ne s'appliquent qu'aux collections indexées par date.",
            )
        }
        Source::CostManagement => {
            ui.horizontal(|ui| {
                ui.add_sized([110.0, 20.0], egui::Label::new(l.t("Scope", "Étendue")));
                ui.radio_value(
                    &mut f.cost_manual,
                    false,
                    l.t("Enrollment number", "Numéro d'inscription"),
                );
                ui.radio_value(
                    &mut f.cost_manual,
                    true,
                    l.t("Manually input scope", "Étendue saisie manuellement"),
                );
            });
            let hint = if f.cost_manual {
                l.t(
                    "/providers/Microsoft.Billing/billingAccounts/<id>, or …/billingAccounts/<id>/billingProfiles/<id>",
                    "/providers/Microsoft.Billing/billingAccounts/<id>, ou …/billingAccounts/<id>/billingProfiles/<id>",
                )
            } else {
                l.t(
                    "The enrollment (EA billing account) number",
                    "Le numéro d'inscription (compte de facturation EA)",
                )
            };
            service_line(
                ui,
                l.t("Scope value", "Valeur de l'étendue"),
                &mut f.location,
                330.0,
                hint,
                acts,
            );
            service_line(
                ui,
                l.t("Number of months", "Nombre de mois"),
                &mut f.months,
                80.0,
                l.t(
                    "0 to 120: the current month and the ones before it; 0: the start and end dates below",
                    "0 à 120 : le mois en cours et ceux qui le précèdent ; 0 : les dates de début et de fin ci-dessous",
                ),
                acts,
            );
            heading(ui, l.t("Advanced options", "Options avancées"));
            for (label, value) in [
                (l.t("Start date", "Date de début"), &mut f.start_date),
                (l.t("End date", "Date de fin"), &mut f.end_date),
            ] {
                service_line(
                    ui,
                    label,
                    value,
                    120.0,
                    l.t(
                        "YYYY-MM-DD; with 0 months, both are required",
                        "AAAA-MM-JJ ; avec 0 mois, les deux sont obligatoires",
                    ),
                    acts,
                );
            }
            l.t(
                "The tables are listed without reading them; each is read with the sign-in below (a Microsoft Entra token for Azure Resource Manager, the one Azure Resource Graph uses), else the token entered for Azure Resource Graph, else BICRAFT_RESOURCE_GRAPH_TOKEN. Microsoft recommends reading these tables no more than once a day.",
                "Les tables sont listées sans être lues ; chacune est lue avec la connexion ci-dessous (un jeton Microsoft Entra pour Azure Resource Manager, celui qu'utilise Azure Resource Graph), sinon le jeton saisi pour Azure Resource Graph, sinon BICRAFT_RESOURCE_GRAPH_TOKEN. Microsoft recommande de ne pas lire ces tables plus d'une fois par jour.",
            )
        }
        Source::OutlookCalendar => {
            heading(ui, l.t("Advanced options", "Options avancées"));
            let mut tree = !f.flat;
            ui.checkbox(
                &mut tree,
                l.t("Hierarchical navigation", "Navigation hiérarchique"),
            );
            f.flat = !tree;
            ui.horizontal(|ui| {
                ui.add_sized(
                    [110.0, 20.0],
                    egui::Label::new(l.t("Column view", "Affichage des colonnes")),
                );
                ui.radio_value(
                    &mut f.all_columns,
                    false,
                    l.t("Basic", "De base##basic columns"),
                );
                ui.radio_value(&mut f.all_columns, true, l.t("All", "Toutes"));
            });
            l.t(
                "Hierarchical navigation lists each calendar's events; without it, one table of every event. Basic gives fourteen columns, All the event's 42 properties.",
                "La navigation hiérarchique liste les événements de chaque calendrier ; sans elle, une table de tous les événements. De base donne quatorze colonnes, Toutes les 42 propriétés de l'événement.",
            )
        }
        // Learn's two regions (SmartsheetGlobal.Contents("US" | "EU")), then the token
        Source::Smartsheet => {
            ui.horizontal(|ui| {
                ui.add_sized([110.0, 20.0], egui::Label::new(l.t("Region", "Région")));
                ui.radio_value(&mut f.eu, false, "US");
                ui.radio_value(&mut f.eu, true, "EU");
            });
            heading(ui, l.t("Credentials", "Informations d'identification"));
            secret_field(ui, l.t("Access token", "Jeton d'accès"), &mut f.secret, acts);
            l.t(
                "Power BI Desktop's OAuth sign-in to Smartsheet is not available: paste an API access token created in Smartsheet. It is sent to the region's API host only and kept in memory for this session only, never in the file. Empty: the token entered before, else BICRAFT_SMARTSHEET_TOKEN.",
                "La connexion OAuth de Power BI Desktop à Smartsheet n'est pas disponible : collez un jeton d'accès à l'API créé dans Smartsheet. Il n'est envoyé qu'à l'hôte de l'API de la région et n'est gardé qu'en mémoire, pour cette session, jamais dans le fichier. Vide : le jeton déjà saisi, sinon BICRAFT_SMARTSHEET_TOKEN.",
            )
        }
        // Learn's three parameters: the data query URL, the display format, the label language
        Source::Sdmx => {
            service_line(
                ui,
                l.t("Data query URL", "URL de la requête de données"),
                &mut f.location,
                330.0,
                l.t(
                    "An SDMX REST data query whose service answers SDMX-CSV: https://<service>/data/<agency>,<dataflow>,<version>/<key>",
                    "Une requête de données SDMX REST dont le service répond en SDMX-CSV : https://<service>/data/<agence>,<flux>,<version>/<clé>",
                ),
                acts,
            );
            ui.label(l.t("Display format", "Format d'affichage"));
            ui.indent("bicraft-get-data-sdmx-display", |ui| {
                for v in SdmxDisplay::ALL {
                    ui.radio_value(&mut f.display, v, v.text(l));
                }
            });
            service_line(
                ui,
                l.t("Label language preference", "Langue de préférence des libellés"),
                &mut f.language,
                200.0,
                l.t(
                    "Optional: IETF BCP 47 tags in order of preference, such as fr-CH, fr, en; empty: the service's own order",
                    "Facultatif : des balises IETF BCP 47 par ordre de préférence, comme fr-CH, fr, en ; vide : l'ordre du service",
                ),
                acts,
            );
            l.t(
                "Anonymous access: nothing is signed in or stored. The query is the table, so Connect reads it once and shows it checked; codes and labels come as the service writes them (FREQ: Frequency).",
                "Accès anonyme : rien n'est connecté ni gardé. La requête est la table : Se connecter la lit une fois et l'affiche cochée ; codes et libellés viennent tels que le service les écrit (FREQ: Frequency).",
            )
        }
        // Learn's Data Source Identifier and CDF API URL; the sign-in below
        Source::Cognite => {
            service_line(
                ui,
                l.t("Data source identifier", "Identificateur de source de données"),
                &mut f.location,
                330.0,
                l.t(
                    "A CDF project name, such as publicdata, or a data model's OData service URL; a guest's ?tenantId=… is dropped: type the tenant in the sign-in below",
                    "Un nom de projet CDF, comme publicdata, ou l'URL du service OData d'un modèle de données ; le ?tenantId=… d'un invité est retiré : saisissez le locataire dans la connexion ci-dessous",
                ),
                acts,
            );
            service_line(
                ui,
                l.t("CDF API URL", "URL de l'API CDF"),
                &mut f.environment,
                330.0,
                l.t(
                    "Optional: https://<cluster>.cognitedata.com, with the API version as its path when the service needs one (…/20230821); empty: https://api.cognitedata.com",
                    "Facultatif : https://<cluster>.cognitedata.com, avec la version de l'API comme chemin quand le service en demande une (…/20230821) ; vide : https://api.cognitedata.com",
                ),
                acts,
            );
            l.t(
                "Microsoft Entra ID only (no token typed here): sign in below for the host that serves the project first. Cognite retires this connector on 2026-12-31; it serves existing reports.",
                "Microsoft Entra ID seulement (aucun jeton saisi ici) : connectez-vous d'abord ci-dessous pour l'hôte qui sert le projet. Cognite retire ce connecteur le 31 décembre 2026 ; il sert les rapports existants.",
            )
        }
        Source::Datamarts => {
            service_line(
                ui,
                l.t("Server", "Serveur"),
                &mut f.location,
                330.0,
                l.t(
                    "The datamart's TDS endpoint, such as abcyz.xxxx-datamart.pbidedicated.windows.net",
                    "Le point de terminaison TDS du datamart, comme abcyz.xxxx-datamart.pbidedicated.windows.net",
                ),
                acts,
            );
            l.t(
                "Microsoft Entra ID only (no SQL Server login, no token typed here): sign in below for this endpoint first. Without a server Power BI Desktop lists the account's datamarts; no public API gives their endpoints, so BIcraft needs the server.",
                "Microsoft Entra ID seulement (ni identifiant SQL Server, ni jeton saisi ici) : connectez-vous d'abord ci-dessous pour ce point de terminaison. Sans serveur, Power BI Desktop liste les datamarts du compte ; aucune API publique ne donne leurs points de terminaison, donc BIcraft a besoin du serveur.",
            )
        }
        // the same of Fabric.Warehouse() and Lakehouse.Contents()
        Source::FabricWarehouse | Source::FabricLakehouse => l.t(
            "Nothing to type: Connect lists your workspaces. Sign in below twice, once to api.fabric.microsoft.com (it lists the workspaces and their items) and once to fabric.microsoft.com (their tables).",
            "Rien à saisir : Se connecter liste vos espaces de travail. Connectez-vous ci-dessous deux fois, une fois à api.fabric.microsoft.com (il liste les espaces de travail et leurs éléments) et une fois à fabric.microsoft.com (leurs tables).",
        ),
        // Synapse.Contents() takes no parameter: the sign-ins below are all it needs
        Source::SynapseWorkspace => l.t(
            "Nothing to type: Connect lists your workspaces. Sign in below twice, once to Azure Resource Manager (it lists the workspaces and pools; the Azure Resource Graph sign-in serves too) and once to sql.azuresynapse.net (the pools' databases and tables).",
            "Rien à saisir : Se connecter liste vos espaces de travail. Connectez-vous ci-dessous deux fois, une fois à Azure Resource Manager (il liste les espaces de travail et les pools ; la connexion d'Azure Resource Graph sert aussi) et une fois à sql.azuresynapse.net (les bases de données et tables des pools).",
        ),
        Source::AtScale | Source::AnalysisServices => {
            let (url_hint, database) = if source == Source::AtScale {
                (
                    l.t(
                        "The XMLA endpoint's URL: https://<host>:10502/xmla/<organization>",
                        "L'URL du point de terminaison XMLA : https://<hôte>:10502/xmla/<organisation>",
                    ),
                    false,
                )
            } else {
                (
                    l.t(
                        "The URL of the server's msmdpump.dll: https://<host>/olap/msmdpump.dll",
                        "L'URL du fichier msmdpump.dll du serveur : https://<hôte>/olap/msmdpump.dll",
                    ),
                    true,
                )
            };
            service_line(
                ui,
                l.t("Server", "Serveur"),
                &mut f.location,
                330.0,
                url_hint,
                acts,
            );
            if database {
                service_line(
                    ui,
                    l.t("Database", "Base de données"),
                    &mut f.database,
                    200.0,
                    l.t(
                        "Optional: list only this database's cubes",
                        "Facultatif : ne lister que les cubes de cette base",
                    ),
                    acts,
                );
            }
            heading(ui, l.t("Credentials", "Informations d'identification"));
            let offered = CubeAuth::offered(source);
            if !offered.contains(&f.cube_auth) {
                f.cube_auth = CubeAuth::Basic;
            }
            ui.horizontal(|ui| {
                for a in offered {
                    ui.radio_value(&mut f.cube_auth, *a, a.text(source, l));
                }
            });
            match f.cube_auth {
                CubeAuth::Basic => {
                    if basic_fields(ui, &mut f.user, &mut f.secret, l) {
                        acts.push(Act::Connect);
                    }
                }
                CubeAuth::Token => secret_field(ui, CubeAuth::Token.text(source, l), &mut f.secret, acts),
                CubeAuth::Anonymous => {}
            }
            if source == Source::AtScale {
                l.t(
                    "Sent over HTTPS only. Kept in memory for this session only, never in the file. Empty: the credential entered before for this endpoint, else BICRAFT_ATSCALE_USER and BICRAFT_ATSCALE_PASSWORD, else BICRAFT_ATSCALE_TOKEN. Windows sign-in (Kerberos) is not supported.",
                    "Envoyées en HTTPS seulement. Gardées en mémoire pour cette session seulement, jamais dans le fichier. Vide : les informations déjà saisies pour ce point de terminaison, sinon BICRAFT_ATSCALE_USER et BICRAFT_ATSCALE_PASSWORD, sinon BICRAFT_ATSCALE_TOKEN. La connexion Windows (Kerberos) n'est pas prise en charge.",
                )
            } else {
                l.t(
                    "A password or token is sent over HTTPS only; an http:// endpoint takes anonymous access only. Kept in memory for this session only, never in the file. Empty: the credential entered before for this endpoint, else its sign-in below, else BICRAFT_ANALYSISSERVICES_USER and BICRAFT_ANALYSISSERVICES_PASSWORD, else BICRAFT_ANALYSISSERVICES_TOKEN. Windows sign-in is not supported.",
                    "Un mot de passe ou un jeton n'est envoyé qu'en HTTPS ; un point de terminaison http:// ne prend que l'accès anonyme. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : les informations déjà saisies pour ce point de terminaison, sinon sa connexion ci-dessous, sinon BICRAFT_ANALYSISSERVICES_USER et BICRAFT_ANALYSISSERVICES_PASSWORD, sinon BICRAFT_ANALYSISSERVICES_TOKEN. La connexion Windows n'est pas prise en charge.",
                )
            }
        }
        _ => {
            service_line(
                ui,
                l.t("Server", "Serveur"),
                &mut f.location,
                330.0,
                l.t(
                    "The cluster's host, or a URL whose host is kept",
                    "L'hôte du cluster, ou une URL dont l'hôte est gardé",
                ),
                acts,
            );
            let port_hint = if source == Source::AmazonOpenSearch {
                l.t("Optional: 443 by default", "Facultatif : 443 par défaut")
            } else {
                l.t("Optional: 9200 by default", "Facultatif : 9200 par défaut")
            };
            service_line(ui, "Port", &mut f.port, 80.0, port_hint, acts);
            let mut encrypted = !f.plain;
            ui.checkbox(&mut encrypted, l.t("Encrypted (SSL)", "Chiffré (SSL)"));
            f.plain = !encrypted;
            heading(ui, l.t("Credentials", "Informations d'identification"));
            search_auth(ui, &mut f.auth, &SearchAuth::ALL, l);
            match f.auth {
                SearchAuth::Anonymous => l.t(
                    "Nothing is stored: the credential entered before for this server, else BICRAFT_OPENSEARCH_USER and BICRAFT_OPENSEARCH_PASSWORD, else BICRAFT_OPENSEARCH_ACCESS_KEY_ID and BICRAFT_OPENSEARCH_SECRET_ACCESS_KEY, else no sign-in.",
                    "Rien n'est gardé : les informations déjà saisies pour ce serveur, sinon BICRAFT_OPENSEARCH_USER et BICRAFT_OPENSEARCH_PASSWORD, sinon BICRAFT_OPENSEARCH_ACCESS_KEY_ID et BICRAFT_OPENSEARCH_SECRET_ACCESS_KEY, sinon aucune connexion.",
                ),
                SearchAuth::Basic => {
                    if basic_fields(ui, &mut f.user, &mut f.secret, l) {
                        acts.push(Act::Connect);
                    }
                    l.t(
                        "A user name and its password, sent over HTTPS only. Kept in memory for this session only, never in the file.",
                        "Un nom d'utilisateur et son mot de passe, envoyés en HTTPS seulement. Gardés en mémoire pour cette session seulement, jamais dans le fichier.",
                    )
                }
                SearchAuth::Aws => {
                    aws_key_fields(ui, f, l, acts);
                    service_line(
                        ui,
                        l.t("Region", "Région"),
                        &mut f.region,
                        160.0,
                        l.t(
                            "Optional: the region the host names (*.<region>.es.amazonaws.com)",
                            "Facultatif : la région que nomme l'hôte (*.<région>.es.amazonaws.com)",
                        ),
                        acts,
                    );
                    l.t(
                        "An AWS access key that signs each request (Signature Version 4), sent over HTTPS only; the session token only for temporary credentials. Kept in memory for this session only, never in the file.",
                        "Une clé d'accès AWS qui signe chaque requête (Signature Version 4), envoyée en HTTPS seulement ; le jeton de session seulement pour des informations d'identification temporaires. Gardée en mémoire pour cette session seulement, jamais dans le fichier.",
                    )
                }
            }
        }
    };
    ui.label(RichText::new(note).color(t.text_dim));
}

/// Sign in with Microsoft Entra ID ([`Source::entra_sign_in`]): the flow, the application
/// registered in the tenant, the tenant, the authority, BigQuery's or Starburst's scope, which Fabric host,
/// remember, the button, then where the sign-in stands.
fn entra_sign_in_fields(ui: &mut Ui, d: &mut GetData, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let source = d.source;
    // what the sign-in is for is typed (a fixed host otherwise: Fabric's, Business Central's)
    let typed = match source {
        Source::Fhir | Source::Intune | Source::AnalysisServices | Source::Datamarts => {
            !d.service.location.trim().is_empty()
        }
        Source::BigQueryEntra => !d.service.scope.trim().is_empty(),
        Source::Kusto | Source::KqlDatabase => !d.cloud.server.trim().is_empty(),
        Source::AzureBlob | Source::AzureDataLake | Source::AzureTable => {
            !d.storage.account.trim().is_empty()
        }
        Source::StarburstEntra => !d.sql.server.trim().is_empty() && !d.service.scope.trim().is_empty(),
        Source::OData => !d.url.trim().is_empty(),
        Source::Dataverse | Source::DataverseLegacy => !d.cloud.server.trim().is_empty(),
        _ => true,
    };
    let s = &mut d.sign_in;
    ui.add_space(6.0);
    ui.label(RichText::new(l.t("Sign-in", "Connexion")).font(theme::bold(13.0)));
    if matches!(
        source,
        Source::FabricWarehouse | Source::FabricLakehouse | Source::FabricSql | Source::FabricSqlAnalytics
    ) {
        ui.horizontal(|ui| {
            ui.add_sized(
                [110.0, 20.0],
                egui::Label::new(l.t("Sign in to", "Se connecter à")),
            );
            ui.radio_value(&mut s.fabric_sql, false, FABRIC_API_HOST);
            ui.radio_value(&mut s.fabric_sql, true, FABRIC_SQL_HOST);
        });
    }
    if source == Source::SynapseWorkspace {
        ui.horizontal(|ui| {
            ui.add_sized(
                [110.0, 20.0],
                egui::Label::new(l.t("Sign in to", "Se connecter à")),
            );
            ui.radio_value(&mut s.fabric_sql, false, "Azure Resource Manager");
            ui.radio_value(&mut s.fabric_sql, true, SYNAPSE_SQL_DOMAIN);
        });
    }
    let form = &mut s.form;
    ui.horizontal(|ui| {
        ui.radio_value(
            &mut form.device,
            false,
            l.t("In the browser", "Dans le navigateur"),
        );
        ui.radio_value(
            &mut form.device,
            true,
            l.t("With a device code", "Avec un code d'appareil"),
        );
    });
    let mut lines = vec![
        (
            l.t("Application ID", "ID d'application"),
            l.t(
                "Empty: BICRAFT_SIGNIN_CLIENT_ID. The public client your organization registered for BIcraft.",
                "Vide : BICRAFT_SIGNIN_CLIENT_ID. Le client public que votre organisation a inscrit pour BIcraft.",
            ),
            &mut form.client_id,
        ),
        (
            l.t("Tenant", "Locataire"),
            l.t(
                "Empty: BICRAFT_SIGNIN_TENANT, else any organization.",
                "Vide : BICRAFT_SIGNIN_TENANT, sinon toute organisation.",
            ),
            &mut form.tenant,
        ),
        (
            l.t("Authority", "Autorité"),
            l.t(
                "Empty: BICRAFT_SIGNIN_AUTHORITY, else https://login.microsoftonline.com.",
                "Vide : BICRAFT_SIGNIN_AUTHORITY, sinon https://login.microsoftonline.com.",
            ),
            &mut form.authority,
        ),
    ];
    if source == Source::BigQueryEntra {
        lines.push((
            l.t("Scope", "Étendue"),
            l.t(
                "Required: the scope of the Microsoft Entra application your Google workforce pool's provider trusts, such as api://<application id>/.default",
                "Obligatoire : l'étendue de l'application Microsoft Entra à laquelle le fournisseur de votre pool d'identités de personnel Google fait confiance, comme api://<ID d'application>/.default",
            ),
            &mut d.service.scope,
        ));
    } else if source == Source::StarburstEntra {
        lines.push((
            l.t("Scope", "Étendue"),
            l.t(
                "Required: the scope of the Starburst coordinator's Microsoft Entra application, as its administrator registered it, such as api://<application id>/.default",
                "Obligatoire : l'étendue de l'application Microsoft Entra du coordinateur Starburst, telle que son administrateur l'a inscrite, comme api://<ID d'application>/.default",
            ),
            &mut d.service.scope,
        ));
    }
    for (label, hint, value) in lines {
        ui.horizontal(|ui| {
            let lb = ui.add_sized([110.0, 20.0], egui::Label::new(label));
            ui.add(
                crate::text_box::TextEdit::singleline(value)
                    .char_limit(512)
                    .desired_width(330.0),
            )
            .labelled_by(lb.id)
            .on_hover_text(hint);
        });
    }
    ui.checkbox(
        &mut form.remember,
        l.t(
            "Stay signed in (kept in this computer's credential store)",
            "Rester connecté (gardé dans le magasin d'informations d'identification de cet ordinateur)",
        ),
    );
    let note = match source {
        Source::Fhir => l.t(
            "Signs in to this server (its audience its base URL, the scope user_impersonation); the token is sent to this server only.",
            "Se connecte à ce serveur (son audience l'URL de base, l'étendue user_impersonation) ; le jeton n'est envoyé qu'à ce serveur.",
        ),
        Source::BigQueryEntra => l.t(
            "Signs in to the application your Google workforce pool trusts; its token is exchanged for a Google token.",
            "Se connecte à l'application à laquelle votre pool d'identités de personnel Google fait confiance ; son jeton est échangé contre un jeton Google.",
        ),
        Source::Intune => l.t(
            "Signs in for this feed (a token for Intune, https://api.manage.microsoft.com/, when the feed is on an Intune host); the token is sent to this feed only.",
            "Se connecte pour ce flux (un jeton pour Intune, https://api.manage.microsoft.com/, quand le flux est sur un hôte Intune) ; le jeton n'est envoyé qu'à ce flux.",
        ),
        Source::FabricWarehouse
        | Source::FabricLakehouse
        | Source::FabricSql
        | Source::FabricSqlAnalytics => l.t(
            "Sign in to both, one after the other: api.fabric.microsoft.com lists the workspace's items through the Fabric REST API, fabric.microsoft.com reads them at their SQL endpoints.",
            "Connectez-vous aux deux, l'un après l'autre : api.fabric.microsoft.com liste les éléments de l'espace de travail par l'API REST de Fabric, fabric.microsoft.com les lit à leurs points de terminaison SQL.",
        ),
        Source::Dataverse => l.t(
            "Signs in to this environment (the scope its own URL); the token is sent to its SQL endpoint only.",
            "Se connecte à cet environnement (l'étendue sa propre URL) ; le jeton n'est envoyé qu'à son point de terminaison SQL.",
        ),
        Source::BusinessCentral => l.t(
            "Signs in to https://api.businesscentral.dynamics.com/, which serves every environment of the account's organization.",
            "Se connecte à https://api.businesscentral.dynamics.com/, qui sert tous les environnements de l'organisation du compte.",
        ),
        Source::Kusto | Source::KqlDatabase => l.t(
            "Signs in to this cluster (the scope its own URL, https://<cluster>/.default); the token is sent to this cluster only.",
            "Se connecte à ce cluster (l'étendue sa propre URL, https://<cluster>/.default) ; le jeton n'est envoyé qu'à ce cluster.",
        ),
        Source::ResourceGraph | Source::CostManagement => l.t(
            "Signs in to Azure Resource Manager (https://management.azure.com/.default): one sign-in that Azure Resource Graph and Azure Cost Management share.",
            "Se connecte à Azure Resource Manager (https://management.azure.com/.default) : une seule connexion que partagent Azure Resource Graph et Azure Cost Management.",
        ),
        Source::AzureBlob | Source::AzureDataLake | Source::AzureTable => l.t(
            "Signs in to Azure Storage (https://storage.azure.com/.default) for this account, used with Organizational account when no token is typed; the token is sent to this account only.",
            "Se connecte à Azure Storage (https://storage.azure.com/.default) pour ce compte, utilisé avec Compte professionnel quand aucun jeton n'est saisi ; le jeton n'est envoyé qu'à ce compte.",
        ),
        Source::OneLake => l.t(
            "Signs in to Azure Storage (https://storage.azure.com/.default) for OneLake (the Azure Storage account onelake); the token is sent to OneLake only.",
            "Se connecte à Azure Storage (https://storage.azure.com/.default) pour OneLake (le compte Azure Storage onelake) ; le jeton n'est envoyé qu'à OneLake.",
        ),
        Source::StarburstEntra => l.t(
            "Signs in to this server with the scope its coordinator's application names; the token is sent to this server only.",
            "Se connecte à ce serveur avec l'étendue que nomme l'application de son coordinateur ; le jeton n'est envoyé qu'à ce serveur.",
        ),
        Source::AnalysisServices => l.t(
            "Signs in to this endpoint (the scope its host's, https://<host>/.default); the token is sent to this endpoint only, over HTTPS.",
            "Se connecte à ce point de terminaison (l'étendue celle de son hôte, https://<hôte>/.default) ; le jeton n'est envoyé qu'à ce point de terminaison, en HTTPS.",
        ),
        Source::OutlookCalendar => l.t(
            "Signs in to Microsoft Graph (https://graph.microsoft.com/.default), with the delegated permissions the application is granted, such as Calendars.Read.",
            "Se connecte à Microsoft Graph (https://graph.microsoft.com/.default), avec les autorisations déléguées accordées à l'application, comme Calendars.Read.",
        ),
        Source::Cognite => l.t(
            "Signs in for the host that serves the project: the data model URL's, else the CDF API URL's, else https://api.cognitedata.com (the scope <scheme>://<host>/.default); the token is sent to that host only.",
            "Se connecte pour l'hôte qui sert le projet : celui de l'URL du modèle de données, sinon celui de l'URL de l'API CDF, sinon https://api.cognitedata.com (l'étendue <schéma>://<hôte>/.default) ; le jeton n'est envoyé qu'à cet hôte.",
        ),
        Source::Datamarts => l.t(
            "Signs in to this endpoint (as an Azure SQL database, the scope https://database.windows.net/.default); the token is sent to this endpoint only.",
            "Se connecte à ce point de terminaison (comme une base Azure SQL, l'étendue https://database.windows.net/.default) ; le jeton n'est envoyé qu'à ce point de terminaison.",
        ),
        // OData, Common Data Service (legacy): a web source's sign-in
        _ => l.t(
            "Signs in for this URL (the scope its host's, <scheme>://<host>/.default); the token is sent to addresses under this URL only.",
            "Se connecte pour cette URL (l'étendue celle de son hôte, <schéma>://<hôte>/.default) ; le jeton n'est envoyé qu'aux adresses sous cette URL.",
        ),
    };
    ui.label(RichText::new(note).color(t.text_dim));
    let ready = !s.busy && typed;
    if ui
        .add_enabled(
            ready,
            egui::Button::new(l.t(
                "Sign in with Microsoft Entra ID",
                "Se connecter avec Microsoft Entra ID",
            )),
        )
        .why(
            ready,
            if s.busy {
                l.t("Signing in…", "Connexion…")
            } else {
                l.t(
                    "Fill in the source's fields first.",
                    "Remplissez d'abord les champs de la source.",
                )
            },
        )
        .clicked()
    {
        acts.push(Act::SignIn);
    }
    if let Some(st) = &s.state {
        crate::source_settings::sign_in_status(ui, st, s.opened.as_deref(), l, t);
    }
}

/// How a search cluster signs in, one of `choices`, in a combo box labelled Authentication.
fn search_auth(ui: &mut Ui, auth: &mut SearchAuth, choices: &[SearchAuth], l: Lang) {
    ui.horizontal(|ui| {
        let r = ui.add_sized(
            [110.0, 20.0],
            egui::Label::new(l.t("Authentication", "Authentification")),
        );
        egui::ComboBox::from_id_salt("bicraft-get-data-search-auth")
            .selected_text(auth.text(l))
            .width(330.0)
            .show_ui(ui, |ui| {
                for a in choices {
                    ui.selectable_value(auth, *a, a.text(l));
                }
            })
            .response
            .labelled_by(r.id);
    });
}

/// The Intune Data Warehouse's days of history (`maxHistoryDays`: not sent, or one of the
/// values Learn lists), in a combo box labelled Days of history.
fn history_days(ui: &mut Ui, days: &mut Option<u32>, l: Lang) {
    let text = |d: Option<u32>| match d {
        None => l
            .t(
                "Not set (the warehouse's default)",
                "Non défini (valeur par défaut de l'entrepôt)",
            )
            .to_string(),
        Some(1) => l.t("1 day", "1 jour").to_string(),
        Some(n) => crate::trn!(l, n, ["{n} day", "{n} days"], ["{n} jour", "{n} jours"]),
    };
    ui.horizontal(|ui| {
        let r = ui.add_sized(
            [110.0, 20.0],
            egui::Label::new(l.t("Days of history", "Jours d'historique")),
        );
        egui::ComboBox::from_id_salt("bicraft-get-data-history-days")
            .selected_text(text(*days))
            .width(330.0)
            .show_ui(ui, |ui| {
                for d in [
                    None,
                    Some(1),
                    Some(2),
                    Some(3),
                    Some(4),
                    Some(5),
                    Some(6),
                    Some(7),
                    Some(14),
                    Some(30),
                ] {
                    ui.selectable_value(days, d, text(d));
                }
            })
            .response
            .labelled_by(r.id);
    });
}

/// A Basic credential (Desktop's Basic tab): a user name and a password, the password emptied
/// once sent. Whether Enter was pressed in the password.
fn basic_fields(ui: &mut Ui, user: &mut String, password: &mut Secret, l: Lang) -> bool {
    labelled_text(ui, l.t("User name", "Nom d'utilisateur"), user, 200.0);
    let r = ui
        .horizontal(|ui| {
            let r = ui.add_sized([110.0, 20.0], egui::Label::new(l.t("Password", "Mot de passe")));
            ui.add(
                crate::text_box::TextEdit::singleline(&mut password.0)
                    .password(true)
                    .char_limit(1024)
                    .desired_width(200.0),
            )
            .labelled_by(r.id)
        })
        .inner;
    r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

/// A Python or R script, what running it means, and the user's allowance.
fn script_fields(ui: &mut Ui, f: &mut OtherForm, source: Source, l: Lang, t: &Tokens) {
    ui.horizontal_top(|ui| {
        let r = ui.add_sized([110.0, 20.0], egui::Label::new(l.t("Script", "Script")));
        ui.add(
            crate::text_box::TextEdit::multiline(&mut f.script)
                .code_editor()
                .lock_focus(false)
                .char_limit(256 * 1024)
                .desired_rows(8)
                .desired_width(330.0),
        )
        .labelled_by(r.id);
    });
    ui.add_space(6.0);
    let (warning, allow) = if source == Source::PythonScript {
        (
            l.t(
                "The script runs on this computer, in your own Python interpreter, with your rights: it can read and change your files and reach the network. Run only a script you trust.",
                "Le script s'exécute sur cet ordinateur, dans votre propre interpréteur Python, avec vos droits : il peut lire et modifier vos fichiers et accéder au réseau. N'exécutez qu'un script de confiance.",
            ),
            l.t(
                "Run this script in my Python interpreter",
                "Exécuter ce script dans mon interpréteur Python",
            ),
        )
    } else {
        (
            l.t(
                "The script runs on this computer, in your own R interpreter, with your rights: it can read and change your files and reach the network. Run only a script you trust.",
                "Le script s'exécute sur cet ordinateur, dans votre propre interpréteur R, avec vos droits : il peut lire et modifier vos fichiers et accéder au réseau. N'exécutez qu'un script de confiance.",
            ),
            l.t(
                "Run this script in my R interpreter",
                "Exécuter ce script dans mon interpréteur R",
            ),
        )
    };
    ui.label(RichText::new(format!("⚠ {warning}")).color(t.warn));
    ui.checkbox(&mut f.allow_script, allow);
}

/// A Web, OData or SharePoint source: its address (Desktop's From Web, Basic), then the
/// credential and the level it applies to (Desktop's Access Web content).
fn url_fields(ui: &mut Ui, d: &mut GetData, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let label = match d.source {
        Source::OData => l.t("Feed URL", "URL du flux"),
        Source::SharePointFolder | Source::SharePointList => l.t("Site URL", "URL du site"),
        Source::Hdfs => l.t("Folder URL", "URL du dossier"),
        _ => "URL",
    };
    let r = labelled_text(ui, label, &mut d.url, 330.0);
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        acts.push(Act::Connect);
    }
    ui.add_space(6.0);
    ui.label(RichText::new(l.t("Credentials", "Informations d'identification")).font(theme::bold(13.0)));
    let url = d.url.clone();
    auth_fields(ui, &mut d.auth, &url, "bicraft-get-data", l, t);
}

/// The credential of a web source: its kind, its fields, the level it applies to. Shared with
/// Data source settings (`crate::source_settings`).
pub fn auth_fields(ui: &mut Ui, a: &mut WebAuth, url: &str, salt: &str, l: Lang, t: &Tokens) {
    ui.horizontal(|ui| {
        let r = ui.add_sized(
            [110.0, 20.0],
            egui::Label::new(l.t("Authentication", "Authentification")),
        );
        egui::ComboBox::from_id_salt(format!("{salt}-auth"))
            .selected_text(a.method.text(l))
            .width(330.0)
            .show_ui(ui, |ui| {
                for m in WebMethod::ALL {
                    ui.selectable_value(&mut a.method, m, m.text(l));
                }
            })
            .response
            .labelled_by(r.id);
    });
    let secret = |ui: &mut Ui, label: &str, s: &mut Secret| {
        ui.horizontal(|ui| {
            let r = ui.add_sized([110.0, 20.0], egui::Label::new(label));
            ui.add(
                crate::text_box::TextEdit::singleline(&mut s.0)
                    .password(true)
                    .char_limit(16 * 1024)
                    .desired_width(330.0),
            )
            .labelled_by(r.id);
        });
    };
    match a.method {
        WebMethod::Anonymous => {}
        WebMethod::Basic | WebMethod::Windows => {
            let r = labelled_text(ui, l.t("User name", "Nom d'utilisateur"), &mut a.user, 330.0);
            if a.method == WebMethod::Windows {
                r.on_hover_text(l.t(
                    "DOMAIN\\user or user@domain.example",
                    "DOMAINE\\utilisateur ou utilisateur@domaine.example",
                ));
            }
            secret(ui, l.t("Password", "Mot de passe"), &mut a.password);
        }
        WebMethod::Key => {
            secret(ui, l.t("Key", "Clé"), &mut a.key);
            labelled_text(ui, l.t("Header", "En-tête"), &mut a.header, 330.0).on_hover_text(l.t(
                "Empty: the key goes in the query parameter the query's ApiKeyName names",
                "Vide : la clé va dans le paramètre de requête que nomme ApiKeyName",
            ));
        }
        WebMethod::Bearer => secret(ui, l.t("Access token", "Jeton d'accès"), &mut a.token),
    }
    if a.method != WebMethod::Anonymous {
        let levels = levels(url);
        if !levels.is_empty() {
            ui.horizontal(|ui| {
                let r = ui.add_sized([110.0, 20.0], egui::Label::new(l.t("Apply to", "Appliquer à")));
                let shown = if a.level.is_empty() {
                    levels.last().cloned().unwrap_or_default()
                } else {
                    a.level.clone()
                };
                egui::ComboBox::from_id_salt(format!("{salt}-level"))
                    .selected_text(clip(&shown, 60))
                    .width(330.0)
                    .show_ui(ui, |ui| {
                        for lv in &levels {
                            if ui.selectable_label(shown == *lv, clip(lv, 80)).clicked() {
                                a.level = lv.clone();
                            }
                        }
                    })
                    .response
                    .labelled_by(r.id);
            });
        }
    }
    ui.label(
        RichText::new(match a.method {
            WebMethod::Anonymous => l.t(
                "Anonymous: no credential is stored; a credential set before for this address is used.",
                "Anonyme : aucune information d'identification n'est enregistrée ; celles déjà définies pour cette adresse sont utilisées.",
            ),
            WebMethod::Bearer => l.t(
                "Paste an access token obtained elsewhere: BIcraft does not run the sign-in. Kept in memory for this session only, never in the file.",
                "Collez un jeton d'accès obtenu ailleurs : BIcraft ne lance pas la connexion. Gardé en mémoire pour cette session seulement, jamais dans le fichier.",
            ),
            WebMethod::Windows => l.t(
                "Signs in with NTLM: the password is never sent. Kept in memory for this session only, never in the file. A server that takes Kerberos only refuses it.",
                "Connexion par NTLM : le mot de passe n'est jamais envoyé. Gardé en mémoire pour cette session seulement, jamais dans le fichier. Un serveur qui n'accepte que Kerberos la refuse.",
            ),
            _ => l.t(
                "Kept in memory for this session only, never in the file.",
                "Gardé en mémoire pour cette session seulement, jamais dans le fichier.",
            ),
        })
        .color(t.text_dim),
    );
}

/// A file or a folder: its path, Browse… or the workspace's files, a text file's delimiter.
fn file_fields(ui: &mut Ui, d: &mut GetData, l: Lang, browse: bool, files: &[String], acts: &mut Vec<Act>) {
    let label = if d.source == Source::Folder {
        l.t("Folder path", "Chemin du dossier")
    } else {
        l.t("File path", "Chemin du fichier")
    };
    let r = labelled_text(ui, label, &mut d.path, 330.0);
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        acts.push(Act::Connect);
    }
    if browse {
        ui.horizontal(|ui| {
            ui.add_space(114.0);
            if ui.button(l.t("Browse…", "Parcourir…")).clicked() {
                acts.push(Act::Browse);
            }
        });
    } else if !files.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(114.0);
            egui::ComboBox::from_id_salt("bicraft-get-data-files")
                .selected_text(l.t("Workspace files…", "Fichiers de l'espace…"))
                .width(330.0)
                .show_ui(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        for f in files {
                            if ui.selectable_label(false, f).clicked() {
                                d.path = f.clone();
                                acts.push(Act::Connect);
                            }
                        }
                    });
                });
        });
    }
    if d.source == Source::Csv {
        labelled_text(ui, l.t("Delimiter", "Délimiteur"), &mut d.delimiter, 60.0).on_hover_text(l.t(
            "Empty: found from the first line. One character, or tab, or where each column starts: 0, 4, 12",
            "Vide : trouvé dans la première ligne. Un caractère, ou tab, ou le début de chaque colonne : 0, 4, 12",
        ));
    }
    if d.source == Source::Pdf {
        labelled_text(ui, l.t("Pages", "Pages"), &mut d.pages, 60.0).on_hover_text(l.t(
            "Empty: all of them. One page, or a range such as 3-7: a long file is read sooner",
            "Vide : toutes. Une page, ou une plage comme 3-7 : un long fichier est lu plus vite",
        ));
    }
    if d.source.is_text_files() {
        let model = l.t("The model's", "Celle du modèle");
        let cultures = bicraft_locale::Locale::all().iter().map(|c| (c.name, c.name));
        choice(
            ui,
            l.t("Culture", "Culture"),
            "culture",
            model,
            cultures,
            &mut d.culture,
        )
        .on_hover_text(l.t(
            "How the file writes its numbers and dates",
            "La façon dont le fichier écrit ses nombres et ses dates",
        ));
        let found = l.t("Detected", "Détecté");
        choice(
            ui,
            l.t("Encoding", "Encodage"),
            "encoding",
            found,
            ENCODINGS,
            &mut d.encoding,
        )
        .on_hover_text(l.t(
            "The code page of the file's characters",
            "La page de codes des caractères du fichier",
        ));
    }
}

/// The encodings offered for a text file: `source.navigate`'s `encoding`, and what is shown.
const ENCODINGS: [(&str, &str); 14] = [
    ("65001", "UTF-8"),
    ("1200", "UTF-16"),
    ("1252", "Windows-1252"),
    ("1250", "Windows-1250"),
    ("1251", "Windows-1251"),
    ("1253", "Windows-1253"),
    ("1254", "Windows-1254"),
    ("1255", "Windows-1255"),
    ("1256", "Windows-1256"),
    ("1257", "Windows-1257"),
    ("932", "Shift-JIS (932)"),
    ("936", "GBK (936)"),
    ("949", "EUC-KR (949)"),
    ("950", "Big5 (950)"),
];

/// A labelled list of `(value, text)`; an empty value is `none`.
fn choice<'a>(
    ui: &mut Ui,
    label: &str,
    id: &str,
    none: &str,
    choices: impl IntoIterator<Item = (&'a str, &'a str)>,
    value: &mut String,
) -> egui::Response {
    let choices: Vec<_> = choices.into_iter().collect();
    let shown = choices
        .iter()
        .find(|(v, _)| *v == value.as_str())
        .map_or(none, |(_, text)| *text);
    ui.horizontal(|ui| {
        let name = ui.add_sized([110.0, 20.0], egui::Label::new(label));
        egui::ComboBox::from_id_salt(("bicraft-get-data", id))
            .selected_text(shown)
            .width(160.0)
            .height(300.0)
            .show_ui(ui, |ui| {
                if ui.selectable_label(value.is_empty(), none).clicked() {
                    value.clear();
                }
                for (v, text) in &choices {
                    if ui.selectable_label(v == value, *text).clicked() {
                        *value = (*v).to_string();
                    }
                }
            })
            .response
            .labelled_by(name.id)
    })
    .inner
}

/// What `source.navigate` remarks on a column of a text file, in the interface's language.
fn remark(w: &Value, l: Lang) -> String {
    let s = |k: &str| clip(w.get(k).and_then(Value::as_str).unwrap_or_default(), 60);
    let (mut column, text, read, other) = (s("column"), s("text"), s("read"), s("other"));
    let also = w
        .get("also")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for name in also.iter().filter_map(Value::as_str).take(5) {
        column.push_str(&format!(", {}", clip(name, 60)));
    }
    if also.len() > 5 {
        column.push_str(", …");
    }
    let row = w.get("row").and_then(Value::as_u64).unwrap_or(0);
    match w.get("kind").and_then(Value::as_str).unwrap_or_default() {
        "day_month" => crate::tr!(
            l,
            "{column}: {text} is read as {read}. It may be {other}: choose the file's culture.",
            "{column} : {text} est lu {read}. Ce peut être {other} : choisissez la culture du fichier.",
            column = column,
            text = text,
            read = read,
            other = other
        ),
        "separator" => crate::tr!(
            l,
            "{column}: {text} is read as {read}. In another culture it is {other}: choose the file's culture.",
            "{column} : {text} est lu {read}. Dans une autre culture c'est {other} : choisissez la culture du fichier.",
            column = column,
            text = text,
            read = read,
            other = other
        ),
        "groups" => crate::tr!(
            l,
            "{column}, row {row}: {text} is read as {read}: choose the file's culture.",
            "{column}, ligne {row} : {text} est lu {read} : choisissez la culture du fichier.",
            column = column,
            row = row,
            text = text,
            read = read
        ),
        "unread" => crate::tr!(
            l,
            "{column}, row {row}: {text} does not read as the column's type and is left blank.",
            "{column}, ligne {row} : {text} ne se lit pas dans le type de la colonne et reste vide.",
            column = column,
            row = row,
            text = text
        ),
        "characters" => crate::tr!(
            l,
            "{column}, row {row}: {text} seems written in another encoding: choose the file's.",
            "{column}, ligne {row} : {text} semble écrit dans un autre encodage : choisissez celui du fichier.",
            column = column,
            row = row,
            text = text
        ),
        "zeros" => crate::tr!(
            l,
            "{column}, row {row}: {text} is read as {read}. If it is a code, make the column text.",
            "{column}, ligne {row} : {text} est lu {read}. Si c'est un code, mettez la colonne en texte.",
            column = column,
            row = row,
            text = text,
            read = read
        ),
        "nested" => crate::tr!(
            l,
            "{column} holds lists or records and is left out: expand it in the query to load its values.",
            "{column} contient des listes ou des enregistrements et est laissée de côté : développez-la dans la requête pour charger ses valeurs.",
            column = column
        ),
        "marks" => crate::tr!(
            l,
            "{column}, row {row}: {text} seems to stand for a missing value. The column is kept as text until these marks are made blank.",
            "{column}, ligne {row} : {text} semble marquer une valeur manquante. La colonne reste en texte tant que ces marques ne sont pas vidées.",
            column = column,
            row = row,
            text = text
        ),
        "blank" => crate::tr!(
            l,
            "{count} lines of the file are empty, from row {row}: each is a row of blanks. Remove blank rows in the query if you do not want them.",
            "{count} lignes du fichier sont vides, à partir de la ligne {row} : chacune fait une ligne de valeurs vides. Supprimez les lignes vides dans la requête si vous n'en voulez pas.",
            count = w.get("count").and_then(Value::as_u64).unwrap_or(0),
            row = row
        ),
        "calendar" => crate::tr!(
            l,
            "{column}: {text} is read as {read}, in the Gregorian calendar. If the years are those of a Hijri calendar, make the column text.",
            "{column} : {text} est lu {read}, dans le calendrier grégorien. Si les années sont celles d'un calendrier hégirien, mettez la colonne en texte.",
            column = column,
            text = text,
            read = read
        ),
        "crossed" => crate::tr!(
            l,
            "The columns are cut where the first lines have spaces, and {count} lines have a value there, cut in two. The first is line {row}: {text}. Give the delimiter, or where the columns start.",
            "Les colonnes sont coupées là où les premières lignes ont des espaces, et {count} lignes y ont une valeur, coupée en deux. La première est la ligne {row} : {text}. Donnez le délimiteur, ou le début des colonnes.",
            count = w.get("count").and_then(Value::as_u64).unwrap_or(0),
            row = row,
            text = text
        ),
        "cut" => crate::tr!(
            l,
            "The lines are cut into {count} columns where all of them have spaces: check them, or give the file's delimiter.",
            "Les lignes sont coupées en {count} colonnes là où toutes ont des espaces : vérifiez-les, ou donnez le délimiteur du fichier.",
            count = w.get("count").and_then(Value::as_u64).unwrap_or(0)
        ),
        "skipped" => crate::tr!(
            l,
            "The lines above the table are left out: {text}",
            "Les lignes au-dessus du tableau sont laissées de côté : {text}",
            text = text
        ),
        _ => clip(
            &crate::engine_words::said(l, w.get("message").and_then(Value::as_str).unwrap_or_default()),
            300,
        ),
    }
}

fn navigator(ui: &mut Ui, d: &mut GetData, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let busy = d.busy;
    let nested = d.levels.len() > 1;
    let Some(n) = d.nav.as_mut() else { return };
    ui.horizontal(|ui| {
        // a level opened from a container: the one above
        if nested
            && ui
                .add_enabled(!busy, egui::Button::new(l.t("Up one level", "Niveau supérieur")))
                .why(!busy, l.t("Loading…", "Chargement…"))
                .clicked()
        {
            acts.push(Act::Up);
        }
        ui.label(RichText::new(clip(&n.path, 120)).color(t.text_dim));
    });
    ui.add_space(4.0);
    let mut focus_first = std::mem::take(&mut n.focus_first);
    ui.horizontal_top(|ui| {
        // the items
        ui.vertical(|ui| {
            ui.set_width(250.0);
            let tree = crate::nav_tree::is_tree(n);
            if labelled_text(ui, l.t("Search", "Rechercher"), &mut n.search, 120.0).changed() && tree {
                crate::nav_tree::open_matches(n);
            }
            let needle = bicraft_env::letters::searched(n.search.trim());
            egui::ScrollArea::vertical()
                .id_salt("bicraft-get-data-items")
                .max_height(340.0)
                .show(ui, |ui| {
                    if n.items.is_empty() {
                        ui.label(
                            RichText::new(l.t("Nothing to load here.", "Rien à charger ici."))
                                .color(t.text_dim),
                        );
                    }
                    // a hierarchical source: a folder per database (docs/formats/desktop-connectors.md)
                    if tree {
                        if let Some(i) = crate::nav_tree::show(ui, n, l, t) {
                            acts.push(Act::Select(i));
                        }
                        return;
                    }
                    let open_hint = l.t(
                        "Open: list what it holds",
                        "Ouvrir : lister ce qu'il contient",
                    );
                    let count = n.items.len();
                    // two sources can give two items of one name: their place tells them apart
                    let list = ui.unique_id();
                    let place = |ui: &Ui, r: &egui::Response, i: usize| {
                        crate::keyboard::place(ui.ctx(), list, r.id, i, count);
                    };
                    for (i, it) in n.items.iter().enumerate() {
                        if !needle.is_empty() && !bicraft_env::letters::searched(&it.name).contains(&needle) {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            let mut on = n.checked.contains(&i);
                            // a container loads nothing itself: it opens
                            let ok = it.error.is_none() && it.open.is_none();
                            let check = ui.add_enabled(ok, egui::Checkbox::without_text(&mut on));
                            let label = crate::tr!(l, "Load {name}", "Charger {name}", name = it.name);
                            check.widget_info(|| {
                                egui::WidgetInfo::selected(egui::Role::CheckBox, ok, on, &label)
                            });
                            place(ui, &check, i);
                            let check = check.why(
                                ok,
                                it.error.clone().unwrap_or_else(|| {
                                    l.t("Open it to choose what to load.", "Ouvrez-le pour choisir quoi charger.")
                                        .to_string()
                                }),
                            );
                            if check.changed() {
                                if on {
                                    n.checked.insert(i);
                                    // ticked, it is shown too: what Load is about to read
                                    if n.selected != Some(i) {
                                        acts.push(Act::Select(i));
                                    }
                                } else {
                                    n.checked.remove(&i);
                                }
                            }
                            let kind = match it.kind.as_str() {
                                "Folder" if it.open.is_some() => l.t("folder", "dossier"),
                                k => kind_text(k, l),
                            };
                            let shown = format!("{}  ({kind})", clip(&it.name, 60));
                            let mut text = RichText::new(match it.open {
                                Some(_) => format!("{shown} ›"),
                                None => shown,
                            });
                            if it.hidden || (!ok && it.open.is_none()) {
                                text = text.color(t.text_dim);
                            }
                            let r = ui.selectable_label(n.selected == Some(i), text);
                            place(ui, &r, i);
                            if std::mem::take(&mut focus_first) {
                                r.request_focus();
                            }
                            let r = match (&it.error, &it.open) {
                                (Some(e), _) => r.on_hover_text(format!("⚠ {}", clip(e, 300))),
                                (None, Some(_)) => r.on_hover_text(open_hint),
                                (None, None) => r,
                            };
                            if r.clicked() {
                                acts.push(Act::Select(i));
                            }
                        });
                        // the selected cube's fields, under it
                        if n.selected == Some(i)
                            && let Some(c) = n.cubes.get_mut(&i)
                            && crate::cube_tree::show(ui, i, c, l, t)
                        {
                            acts.push(Act::Fields(i));
                        }
                    }
                });
        });
        rule(ui, t, 360.0);
        // the preview
        ui.vertical(|ui| {
            ui.set_width(470.0);
            ui.set_min_height(340.0);
            match (n.selected.and_then(|i| n.items.get(i)), &n.preview) {
                (None, _) => {
                    ui.label(
                        RichText::new(l.t(
                            "Click an item to preview it.",
                            "Cliquez sur un élément pour en voir un aperçu.",
                        ))
                        .color(t.text_dim),
                    );
                }
                (Some(it), p) => {
                    ui.label(RichText::new(clip(&it.name, 80)).font(theme::bold(14.0)));
                    match p {
                        None => {
                            ui.spinner();
                        }
                        Some(Err(e)) => {
                            ui.label(RichText::new(format!("⚠ {}", clip(e, 600))).color(t.warn));
                        }
                        Some(Ok(p)) => {
                            if !it.warnings.is_empty() {
                                let lines = it.warnings.iter().map(|w| format!("⚠ {}", remark(w, l)));
                                let text = lines.collect::<Vec<_>>().join("\n");
                                let r = egui::ScrollArea::vertical()
                                    .id_salt("bicraft-get-data-remarks")
                                    .max_height(110.0)
                                    .show(ui, |ui| ui.label(RichText::new(&text).color(t.warn)))
                                    .inner;
                                crate::keyboard::live_region(ui.ctx(), r.id, &text);
                            }
                            if let (Some(m), Some(i)) = (&it.marks, n.selected) {
                                let (label, hint) = if m.blank {
                                    (
                                        l.t("Keep the marks as text", "Garder les marques en texte"),
                                        l.t(
                                            "The columns are text again, as the file writes them",
                                            "Les colonnes redeviennent du texte, comme dans le fichier",
                                        ),
                                    )
                                } else {
                                    (
                                        l.t("Make the marks blank", "Vider les marques"),
                                        l.t(
                                            "Texts such as NA or - become blank and the columns get their type",
                                            "Les textes comme NA ou - deviennent vides et les colonnes prennent leur type",
                                        ),
                                    )
                                };
                                let r = ui.add_enabled(!busy, egui::Button::new(label));
                                if r.why(!busy, l.t("Loading…", "Chargement…")).on_hover_text(hint).clicked() {
                                    acts.push(Act::Marks(i));
                                }
                            }
                            // (a record is no value of a table: left alone, its column is not loaded)
                            let records = p.rows.iter().flatten().any(|v| v == "[Record]");
                            let mut expand = n.expand_records;
                            if records
                                && ui
                                    .checkbox(
                                        &mut expand,
                                        l.t(
                                            "Load a column for each field of the records",
                                            "Charger une colonne pour chaque champ des enregistrements",
                                        ),
                                    )
                                    .on_hover_text(l.t(
                                        "Without it, a column shown as [Record] is left out, or stops the load",
                                        "Sans cela, une colonne affichée [Record] est laissée de côté, ou arrête le chargement",
                                    ))
                                    .changed()
                            {
                                acts.push(Act::ExpandRecords(expand));
                            }
                            preview_grid(ui, p, l, t);
                            // a FHIR type's records, lists and arrays of elements: said before Load
                            let nested = nested_columns(p);
                            if n.connectors.iter().any(|c| c == "fhir") && !nested.is_empty() {
                                let text = crate::tr!(l, "⚠ {nested} hold records, lists or nested tables, which a column of the model cannot hold: expand or remove these columns with Transform data before loading this table.", "⚠ {nested} contiennent des enregistrements, des listes ou des tables imbriquées, qu'une colonne du modèle ne peut pas contenir : développez ou supprimez ces colonnes avec Transformer les données avant de charger cette table.", nested = nested.join(", "));
                                let r = ui.label(RichText::new(&text).color(t.warn));
                                crate::keyboard::live_region(ui.ctx(), r.id, &text);
                            }
                        }
                    }
                }
            }
        });
    });
}

/// Why the last call failed; Transform data, Back and the count at the left, then Load and Cancel.
fn navigator_footer(ui: &mut Ui, d: &GetData, l: Lang, t: &Tokens, acts: &mut Vec<Act>, close: &mut bool) {
    if let Some(p) = &d.problem {
        ui.label(RichText::new(format!("⚠ {p}")).color(t.warn));
    }
    let busy = d.busy;
    let checked = d.nav.as_ref().map_or(0, |n| n.checked.len());
    let ok = !busy && checked > 0;
    let primary = widgets::Primary {
        label: l.t("Load", "Charger"),
        enabled: ok,
        why: if busy {
            l.t("Loading…", "Chargement…")
        } else {
            l.t("Tick the items to load.", "Cochez les éléments à charger.")
        },
    };
    let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |ui| {
        if busy {
            ui.spinner();
        }
        let why = l.t(
            "Tick the items to transform.",
            "Cochez les éléments à transformer.",
        );
        let r = ui.add_enabled(
            ok,
            egui::Button::new(l.t("Transform data", "Transformer les données")),
        );
        let r = if ok {
            r.on_hover_text(l.t(
                "Open the items in the Power Query editor; Close & Apply loads them",
                "Ouvre les éléments dans l'éditeur Power Query ; Fermer et appliquer les charge",
            ))
        } else {
            r.why_disabled(why)
        };
        if r.clicked() && ok {
            acts.push(Act::Transform);
        }
        if ui.button(l.t("Back", "Retour")).clicked() {
            acts.push(Act::Back);
        }
        if checked > 0 {
            ui.label(
                RichText::new(crate::trn!(
                    l,
                    checked,
                    ["{n} selected", "{n} selected"],
                    ["{n} sélectionné", "{n} sélectionnés"]
                ))
                .color(t.text_dim),
            );
        }
    });
    if footer.ok() {
        acts.push(Act::Load);
    }
    *close |= footer.cancel.clicked();
}

pub(crate) fn kind_text(kind: &str, l: Lang) -> &'static str {
    match kind {
        "View" => l.t("view", "vue"),
        "Query" => l.t("query", "requête"),
        "Sheet" => l.t("sheet", "feuille"),
        "Report" => l.t("report", "rapport"),
        "Workspace" => l.t("workspace", "espace de travail"),
        "ServerlessSqlPool" => l.t("serverless SQL pool", "pool SQL serverless"),
        "DedicatedSqlPool" => l.t("dedicated SQL pool", "pool SQL dédié"),
        "Database" => l.t("database", "base de données"),
        "Page" => l.t("page", "page"),
        "Table" => l.t("table", "tableau"),
        "DefinedName" => l.t("named range", "plage nommée"),
        "Suggested" => l.t("suggested table", "table suggérée"),
        "File" => l.t("file", "fichier"),
        "List" => l.t("list", "liste"),
        "Record" => l.t("record", "enregistrement"),
        "Folder" => l.t("file list", "liste de fichiers"),
        "Combined" => l.t("files appended", "fichiers ajoutés"),
        "Cube" => l.t("cube", "cube"),
        "Perspective" => l.t("perspective", "perspective"),
        "Dimension" => l.t("dimension", "dimension"),
        "Measure" => l.t("measure", "mesure"),
        _ => l.t("item", "élément"),
    }
}

/// A cell of a preview as text.
fn cell(v: &Value, l: Lang) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => clip(s, MAX_CELL),
        Value::Bool(b) => if *b {
            l.t("True", "Vrai")
        } else {
            l.t("False", "Faux")
        }
        .to_string(),
        other => clip(&other.to_string(), MAX_CELL),
    }
}

/// The preview's columns that hold a nested value, which `query.preview` shows as `[Table]`,
/// `[Record]` or `[List]` (only when the rows do not load as they are).
fn nested_columns(p: &Preview) -> Vec<&str> {
    p.columns
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            p.rows.iter().any(|r| {
                r.get(*i)
                    .and_then(Value::as_str)
                    .is_some_and(|v| matches!(v, "[Table]" | "[Record]" | "[List]"))
            })
        })
        .map(|(_, (name, _))| name.as_str())
        .collect()
}

fn preview_grid(ui: &mut Ui, p: &Preview, l: Lang, t: &Tokens) {
    egui::ScrollArea::both()
        .id_salt("bicraft-get-data-preview")
        .max_height(300.0)
        .show(ui, |ui| {
            egui::Grid::new("bicraft-get-data-grid")
                .striped(true)
                .spacing(egui::vec2(12.0, 3.0))
                .show(ui, |ui| {
                    for (name, ty) in &p.columns {
                        ui.label(RichText::new(clip(name, MAX_CELL)).font(theme::bold(12.0)))
                            .on_hover_text(ty);
                    }
                    ui.end_row();
                    for r in &p.rows {
                        for v in r {
                            ui.label(RichText::new(cell(v, l)).color(t.text));
                        }
                        ui.end_row();
                    }
                });
        });
    cut_notes(ui, p, l, t.warn);
    if p.truncated {
        ui.label(
            RichText::new(crate::tr!(
                l,
                "The first {max} rows.",
                "Les {max} premières lignes.",
                max = PREVIEW_ROWS
            ))
            .color(t.text_dim),
        );
    }
}
