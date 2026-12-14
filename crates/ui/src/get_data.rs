//! Home › Get data (G58; Power BI Desktop's Get data and Navigator): a dialog that first shows
//! the sources BIcraft's Power Query evaluator reads (an Excel workbook, a text or CSV file, a
//! JSON file, an XML file, a Parquet file, an Access database, a folder, a SQL Server, PostgreSQL, MySQL, MariaDB, IBM Db2, IBM Informix, SAP HANA or Vertica
//! database, a ClickHouse, Spark or Impala server, an Exasol cluster, a Hive LLAP or Azure HDInsight Interactive Query database; Enter
//! data; a
//! blank query through `table.import`'s form), then, once a file is picked (or a server and
//! database typed) and Connect runs `source.navigate`, the Navigator: the source's items with a
//! check box each, a preview of the one clicked (`query.preview` on its query), and Load, which
//! runs `source.load` with the checked items (one undo step). Transform data opens the checked
//! items in the Power Query editor (`crate::pq_editor`) instead, as new queries.
//!
//! Web, OData feed, SharePoint folder and SharePoint list take an http(s) address and, optionally,
//! a credential (anonymous, basic, Web API key, bearer token) and the level (URL prefix) it
//! applies to: Connect first runs `source.credentials {kind: web, …}` when one is chosen (the
//! secrets are emptied once sent), then `source.navigate {kind: web | odata | sharepoint_folder |
//! sharepoint_list, url}`; previews and Load pass the answer's `allow_connectors` (`web`,
//! `odata`, `sharepoint`).
//!
//! A Snowflake account or a Databricks SQL warehouse (G58) takes a host, a warehouse (an HTTP path
//! for Databricks), an optional role and database (or catalog) and an access token: Connect first
//! runs `source.credentials {kind: snowflake | databricks, server, token}` when a token is typed
//! (the field is emptied once sent), then `source.navigate`.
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
//! connector), with none either; Vertica (G21) `{kind: vertica}` a server, a database and a login,
//! without a statement (`Vertica.Database`, the PostgreSQL connector's client in its Vertica mode).
//! ClickHouse (G21) `{kind: clickhouse}` a server (`host[:port]`, 8443 by default), an optional
//! database (none: every database) and a login, without a statement (`ClickHouse.Database`).
//! Exasol (G21) `{kind: exasol}` a server, whether the connection is encrypted and a login,
//! without a database or a statement (`Exasol.Database`).
//! Each database entry: Connect first runs `source.credentials` with the login
//! (held by the session in memory only; the password field is emptied once sent and never kept
//! in [`App::sent`]), then `source.navigate`; previews and Load pass the answer's
//! `allow_connectors`.
//!
//! The ribbon's Get data button, the palette's `source.navigate` and `source.load` without
//! their values open the dialog ([`intercept`]); programmatic calls never do.
//!
//! Opening a `.pbids` file opens the dialog on its first connection ([`open_pbids`]): the Navigator
//! of a local file or folder, or the database or address filled in for Connect (G103).

use std::collections::BTreeSet;

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};
use crate::widgets;

pub const NAVIGATE: &str = "source.navigate";
pub const LOAD: &str = "source.load";
pub const CREDENTIALS: &str = "source.credentials";
/// The commands the dialog runs (the coverage test reads it).
pub const COMMANDS: &[&str] = &[
    NAVIGATE,
    LOAD,
    CREDENTIALS,
    "query.preview",
    "table.import",
    "table.enter_data",
];
/// Rows a preview shows.
const PREVIEW_ROWS: usize = 50;
/// Most items listed.
const MAX_LISTED: usize = 1000;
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
    Access,
    Folder,
    Sql,
    Postgres,
    MySql,
    MariaDb,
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
    Redshift,
    Vertica,
    ClickHouse,
    Snowflake,
    Databricks,
    Web,
    OData,
    SharePointFolder,
    SharePointList,
}

impl Source {
    pub const ALL: [Source; 33] = [
        Source::Excel,
        Source::Csv,
        Source::Json,
        Source::Xml,
        Source::Parquet,
        Source::Access,
        Source::Folder,
        Source::Sql,
        Source::Postgres,
        Source::MySql,
        Source::MariaDb,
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
        Source::Redshift,
        Source::Vertica,
        Source::ClickHouse,
        Source::Snowflake,
        Source::Databricks,
        Source::Web,
        Source::OData,
        Source::SharePointFolder,
        Source::SharePointList,
    ];

    /// Whether the source is a database server (a server, a database, a login).
    fn is_database(self) -> bool {
        matches!(
            self,
            Source::Sql
                | Source::Postgres
                | Source::MySql
                | Source::MariaDb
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
                | Source::Redshift
                | Source::Vertica
                | Source::ClickHouse
        )
    }

    /// Whether the source names a database besides the server (SAP HANA's, Exasol's, Spark's and
    /// Impala's functions take the server alone: its schemas or databases come first in the
    /// Navigator).
    fn takes_database(self) -> bool {
        !matches!(
            self,
            Source::Hana | Source::Exasol | Source::Spark | Source::Impala
        )
    }

    /// Whether the database may be left empty (MariaDB's and ClickHouse's Navigators then list
    /// every database).
    fn database_optional(self) -> bool {
        matches!(self, Source::MariaDb | Source::ClickHouse)
    }

    /// Whether the database runs a SQL statement typed in the gallery (the Azure PostgreSQL and
    /// MySQL, MariaDB, Amazon Redshift, Vertica, ClickHouse, Exasol, Spark, Impala and Hive LLAP
    /// functions take none).
    fn takes_statement(self) -> bool {
        !matches!(
            self,
            Source::AzurePostgres
                | Source::AzureMySql
                | Source::MariaDb
                | Source::Redshift
                | Source::Vertica
                | Source::ClickHouse
                | Source::Exasol
                | Source::Spark
                | Source::Impala
                | Source::HiveLlap
                | Source::AzureHiveLlap
        )
    }

    /// The `kind` of `source.credentials` (the connector's).
    fn credential_kind(self) -> &'static str {
        match self {
            Source::AzureSql | Source::AzureSynapse | Source::AzureSqlMi => "sqlserver",
            Source::AzurePostgres | Source::Redshift => "postgresql",
            Source::AzureMySql => "mysql",
            other => other.kind(),
        }
    }

    /// Whether the source is a cloud warehouse (a host, a warehouse, a token).
    fn is_cloud(self) -> bool {
        matches!(self, Source::Snowflake | Source::Databricks)
    }

    /// Whether the source is read from a URL.
    fn is_url(self) -> bool {
        matches!(
            self,
            Source::Web | Source::OData | Source::SharePointFolder | Source::SharePointList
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
            Source::Access => "access",
            Source::Folder => "folder",
            Source::Sql => "sqlserver",
            Source::Postgres => "postgresql",
            Source::MySql => "mysql",
            Source::MariaDb => "mariadb",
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
            Source::Redshift => "amazon_redshift",
            Source::Vertica => "vertica",
            Source::ClickHouse => "clickhouse",
            Source::Snowflake => "snowflake",
            Source::Databricks => "databricks",
            Source::Web => "web",
            Source::OData => "odata",
            Source::SharePointFolder => "sharepoint_folder",
            Source::SharePointList => "sharepoint_list",
        }
    }

    pub fn text(self, l: Lang) -> &'static str {
        match self {
            Source::Excel => l.t("Excel workbook", "Classeur Excel"),
            Source::Csv => l.t("Text/CSV", "Texte/CSV"),
            Source::Json => "JSON",
            Source::Xml => "XML",
            Source::Parquet => "Parquet",
            Source::Access => l.t("Access database", "Base de données Access"),
            Source::Folder => l.t("Folder", "Dossier"),
            Source::Sql => l.t("SQL Server database", "Base de données SQL Server"),
            Source::Postgres => l.t("PostgreSQL database", "Base de données PostgreSQL"),
            Source::MySql => l.t("MySQL database", "Base de données MySQL"),
            Source::MariaDb => "MariaDB",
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
            Source::Redshift => "Amazon Redshift",
            Source::Vertica => "Vertica",
            Source::ClickHouse => "ClickHouse",
            Source::Snowflake => "Snowflake",
            Source::Databricks => "Databricks",
            Source::Web => "Web",
            Source::OData => l.t("OData feed", "Flux OData"),
            Source::SharePointFolder => l.t("SharePoint folder", "Dossier SharePoint"),
            Source::SharePointList => l.t("SharePoint list", "Liste SharePoint"),
        }
    }

    fn about(self, l: Lang) -> &'static str {
        match self {
            Source::Excel => l.t(
                "The sheets, tables and named ranges of an .xlsx or .xlsm file.",
                "Les feuilles, tableaux et plages nommées d'un fichier .xlsx ou .xlsm.",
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
                "A Parquet file: its columns, typed by the file. Nested and repeated columns are not read.",
                "Un fichier Parquet : ses colonnes, typées par le fichier. Les colonnes imbriquées ou répétées ne sont pas lues.",
            ),
            Source::Access => l.t(
                "The tables and saved queries of an Access database (.accdb, .mdb), its columns typed by the file. Simple saved queries run (one table or a join, conditions, sorting, DISTINCT, TOP); the others are listed with the reason and their SQL; encrypted or password-protected databases are not read.",
                "Les tables et requêtes enregistrées d'une base de données Access (.accdb, .mdb), ses colonnes typées par le fichier. Les requêtes enregistrées simples sont exécutées (une table ou une jointure, conditions, tri, DISTINCT, TOP) ; les autres sont listées avec la raison et leur SQL ; les bases chiffrées ou protégées par un mot de passe ne sont pas lues.",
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
            Source::Redshift => l.t(
                "The tables and views of an Amazon Redshift cluster's or serverless workgroup's database, by schema, through the PostgreSQL connector. The connection is always encrypted, whatever BICRAFT_POSTGRESQL_ENCRYPT says; the port is 5439 unless given.",
                "Les tables et vues d'une base d'un cluster ou d'un groupe de travail sans serveur Amazon Redshift, par schéma, par le connecteur PostgreSQL. La connexion est toujours chiffrée, quoi que dise BICRAFT_POSTGRESQL_ENCRYPT ; le port est 5439 sauf s'il est indiqué.",
            ),
            Source::ClickHouse => l.t(
                "The tables and views of each database of a ClickHouse server, read through its HTTP interface. The connection is HTTPS unless BICRAFT_CLICKHOUSE_ENCRYPT says otherwise; the user name and password are kept in memory for this session only, never in the file; the port is 8443 unless given.",
                "Les tables et vues de chaque base d'un serveur ClickHouse, lues par son interface HTTP. La connexion passe par HTTPS sauf si BICRAFT_CLICKHOUSE_ENCRYPT dit autre chose ; le nom d'utilisateur et le mot de passe ne sont gardés qu'en mémoire, pour cette session, jamais dans le fichier ; le port est 8443 sauf s'il est indiqué.",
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
        }
    }

    fn icon(self) -> Icon {
        match self {
            Source::Folder => Icon::Folder,
            Source::Sql => Icon::Server,
            Source::Postgres
            | Source::MySql
            | Source::MariaDb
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
            | Source::Redshift
            | Source::Vertica
            | Source::ClickHouse => Icon::Server,
            Source::Snowflake | Source::Databricks => Icon::Server,
            Source::Web => Icon::Language,
            Source::OData => Icon::Link,
            Source::SharePointFolder => Icon::Folder,
            Source::Json | Source::Xml | Source::Parquet | Source::Access => Icon::File,
            _ => Icon::Table,
        }
    }

    fn extensions(self) -> Option<&'static [&'static str]> {
        match self {
            Source::Excel => Some(&["xlsx", "xlsm"]),
            Source::Csv => Some(&["csv", "tsv", "txt", "prn"]),
            Source::Json => Some(&["json"]),
            Source::Xml => Some(&["xml"]),
            Source::Parquet => Some(&["parquet"]),
            Source::Access => Some(&["accdb", "mdb"]),
            Source::Folder
            | Source::Sql
            | Source::Postgres
            | Source::MySql
            | Source::MariaDb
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
            | Source::Redshift
            | Source::Vertica
            | Source::ClickHouse
            | Source::Snowflake
            | Source::Databricks
            | Source::Web
            | Source::OData
            | Source::SharePointFolder
            | Source::SharePointList => None,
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
}

/// A preview read once.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub columns: Vec<(String, String)>,
    pub rows: Vec<Vec<Value>>,
    pub truncated: bool,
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
    /// Impala's anonymous access instead of a login.
    pub anonymous: bool,
    /// Exasol without encryption (`Exasol.Database(server, "No")`); off: encrypted, `"Yes"`.
    pub plain: bool,
}

/// A Snowflake account's or a Databricks warehouse's connection, typed in the gallery.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloudForm {
    /// The account host (Snowflake) or the workspace host (Databricks).
    pub server: String,
    /// The warehouse (Snowflake) or the SQL warehouse's HTTP path (Databricks).
    pub warehouse: String,
    /// A role (Snowflake only); empty: the user's default.
    pub role: String,
    /// One database (Snowflake) or catalog (Databricks) to list; empty: every one.
    pub database: String,
    /// An access token; empty: the token entered before for this host, else the environment's.
    pub token: Secret,
}

/// How a web source authenticates (`source.credentials {kind: web, authentication}`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WebMethod {
    /// Nothing is stored: the credential the session already holds for the URL, else anonymous.
    #[default]
    Anonymous,
    Basic,
    Key,
    Bearer,
}

impl WebMethod {
    pub const ALL: [WebMethod; 4] = [
        WebMethod::Anonymous,
        WebMethod::Basic,
        WebMethod::Key,
        WebMethod::Bearer,
    ];

    pub fn name(self) -> &'static str {
        match self {
            WebMethod::Anonymous => "anonymous",
            WebMethod::Basic => "basic",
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
            WebMethod::Basic => {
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
    pub path: String,
    /// A text file's delimiter; empty: detected.
    pub delimiter: String,
    pub sql: SqlForm,
    /// A Snowflake account or a Databricks warehouse.
    pub cloud: CloudForm,
    /// The address of a Web, OData or SharePoint source.
    pub url: String,
    /// The credential of a Web, OData or SharePoint source.
    pub auth: WebAuth,
    pub nav: Option<Nav>,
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
    Load(u64),
    /// Edit data's read of the table (`crate::enter_data`).
    Read(u64),
    /// The grid's Load (`crate::enter_data`).
    Enter(u64),
}

/// Opens the gallery.
pub fn open(app: &mut App) {
    open_on(app, Source::Excel);
}

fn open_on(app: &mut App, source: Source) {
    app.cmd.get_data = Some(GetData {
        source,
        path: String::new(),
        delimiter: String::new(),
        sql: SqlForm::default(),
        cloud: CloudForm::default(),
        url: String::new(),
        auth: WebAuth::default(),
        nav: None,
        busy: false,
        problem: None,
        generation: 0,
    });
}

/// Get data and Load open the dialog when run without their values (a ribbon or palette click);
/// the palette's Data source credentials without a server opens it on SQL Server database.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    let source = match id {
        NAVIGATE if params.get("path").is_none() && params.get("server").is_none() => Source::Excel,
        LOAD if params.get("tables").is_none() => Source::Excel,
        CREDENTIALS if params.get("server").is_none() && params.get("url").is_none() => Source::Sql,
        _ => return false,
    };
    open_on(app, source);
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

/// The answer of one of the dialog's commands.
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    if matches!(step, Step::Read(_) | Step::Enter(_)) {
        crate::enter_data::answer(app, step, r);
        return;
    }
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    match step {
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
                        })
                        .collect();
                    // a source of one item comes checked and shown, as Desktop's text files
                    let one = items.len() == 1 && items.first().is_some_and(|i| i.error.is_none());
                    // the source of a .pbids file: its gallery entry shows
                    if v.get("pbids").is_some()
                        && let Some(src) = Source::ALL.into_iter().find(|x| x.kind() == s(&v, "kind"))
                    {
                        d.source = src;
                    }
                    let path = match (v.get("server"), v.get("url")) {
                        (Some(_), _) if s(&v, "database").is_empty() => s(&v, "server"),
                        (Some(_), _) => format!("{} › {}", s(&v, "server"), s(&v, "database")),
                        (None, Some(_)) => s(&v, "url"),
                        _ => s(&v, "path"),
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
                    });
                    d.problem = None;
                    if one {
                        select(app, 0);
                    }
                }
                Err(e) => d.problem = Some(clip(&e, 600)),
            }
        }
        Step::Preview(g, i) if g == d.generation => {
            if let Some(n) = d.nav.as_mut()
                && n.selected == Some(i)
            {
                n.preview = Some(r.map(|v| preview_of(&v, PREVIEW_ROWS)));
            }
        }
        Step::Load(g) if g == d.generation => {
            d.busy = false;
            match r {
                Ok(_) => app.cmd.get_data = None,
                Err(e) => d.problem = Some(clip(&e, 600)),
            }
        }
        _ => {}
    }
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
    let path = d.path.trim().to_string();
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
    if d.source == Source::Csv && !d.delimiter.is_empty() {
        p["delimiter"] = json!(d.delimiter);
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
    let user = d.sql.user.trim().to_string();
    if user.is_empty() && !anonymous {
        navigate(app);
        return;
    }
    let password = std::mem::take(&mut d.sql.password).0;
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    d.problem = None;
    let g = d.generation;
    let kind = d.source.credential_kind();
    let params = if anonymous {
        json!({"kind": kind, "server": server, "authentication": "anonymous"})
    } else {
        json!({"kind": kind, "server": server, "user": user, "password": password})
    };
    app.run(
        Call {
            id: CREDENTIALS,
            params,
        },
        Then::GetData(Step::Credentials(g)),
    );
}

/// Connect on a Snowflake account or a Databricks warehouse: `source.credentials` when a token is
/// typed (the field is emptied at once), then `source.navigate`.
fn connect_cloud(app: &mut App) {
    let l = app.lang;
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    let server = d.cloud.server.trim().to_string();
    if server.is_empty() || d.cloud.warehouse.trim().is_empty() {
        d.problem = Some(
            if d.source == Source::Snowflake {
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
    if d.cloud.token.is_empty() {
        navigate(app);
        return;
    }
    let token = std::mem::take(&mut d.cloud.token).0;
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    d.problem = None;
    let g = d.generation;
    let kind = d.source.kind();
    app.run(
        Call {
            id: CREDENTIALS,
            params: json!({"kind": kind, "server": server, "token": token.trim()}),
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
    let p = if d.source.is_cloud() {
        let c = &d.cloud;
        let mut p = json!({"kind": d.source.kind(), "server": c.server.trim()});
        if d.source == Source::Snowflake {
            p["warehouse"] = json!(c.warehouse.trim());
            if !c.role.trim().is_empty() {
                p["role"] = json!(c.role.trim());
            }
        } else {
            p["http_path"] = json!(c.warehouse.trim());
        }
        if !c.database.trim().is_empty() {
            p["database"] = json!(c.database.trim());
        }
        p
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
            p["database"] = json!(d.sql.database.trim());
        }
        if d.source.takes_statement() && !d.sql.query.trim().is_empty() {
            p["query"] = json!(d.sql.query.trim());
        }
        if matches!(d.source, Source::Spark | Source::HiveLlap) {
            p["protocol"] = json!(if d.sql.http { "http" } else { "standard" });
        }
        if d.source == Source::Exasol {
            p["encrypted"] = json!(!d.sql.plain);
        }
        p
    };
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
    n.selected = Some(i);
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
/// one no table and no other checked item has.
pub fn table_names(items: &[&Item], taken: &[String]) -> Vec<String> {
    let mut used: Vec<String> = taken.to_vec();
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        let base = if it.name.trim().is_empty() {
            "Query".to_string()
        } else {
            it.name.trim().to_string()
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

/// The `source.load` call of the checked items.
pub fn load_call(app: &App) -> Option<Call> {
    let n = app.cmd.get_data.as_ref()?.nav.as_ref()?;
    let items: Vec<&Item> = n.checked.iter().filter_map(|i| n.items.get(*i)).collect();
    if items.is_empty() {
        return None;
    }
    let names = table_names(&items, &taken(app));
    let tables: Vec<Value> = items
        .iter()
        .zip(names)
        .map(|(it, name)| json!({"name": name, "m": it.m}))
        .collect();
    let mut params = json!({"tables": tables});
    source_params(&mut params, n);
    Some(Call { id: LOAD, params })
}

fn load(app: &mut App) {
    let Some(c) = load_call(app) else { return };
    let Some(d) = app.cmd.get_data.as_mut() else {
        return;
    };
    d.generation = d.generation.wrapping_add(1);
    d.busy = true;
    d.problem = None;
    let g = d.generation;
    app.run(c, Then::GetData(Step::Load(g)));
}

/// Transform data: the checked items open in the Power Query editor as new queries (named as
/// Load would name their tables); Close & Apply there loads them.
fn transform(app: &mut App) {
    let Some(c) = load_call(app) else { return };
    let new: Vec<(String, String)> = c.params["tables"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| (s(t, "name"), s(t, "m")))
        .collect();
    let root = c.params["data_root"].as_str().map(str::to_string);
    app.cmd.get_data = None;
    crate::pq_editor::open(app, new, root);
}

/// What a click in the dialog asks for (applied after drawing).
enum Act {
    Connect,
    Browse,
    Select(usize),
    Load,
    Transform,
    Back,
    EnterData,
    Blank,
}

/// Draws the open dialog.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.get_data.clone() else {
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
            ui.set_width(760.0);
            match d.nav.is_some() {
                false => gallery(ui, &mut d, l, &t, browse, &files, &mut acts, &mut close),
                true => navigator(ui, &mut d, l, &t, &mut acts, &mut close),
            }
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close = true;
    }
    app.cmd.get_data = (open && !close).then_some(d);
    for a in acts {
        match a {
            Act::Connect => connect(app),
            Act::Browse => pick(app),
            Act::Select(i) => select(app, i),
            Act::Load => load(app),
            Act::Transform => transform(app),
            Act::Back => {
                if let Some(d) = app.cmd.get_data.as_mut() {
                    d.nav = None;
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
}

/// Browse…: the shell's data dialog.
fn pick(app: &mut App) {
    let l = app.lang;
    let Some(d) = app.cmd.get_data.as_ref() else {
        return;
    };
    let source = d.source;
    let picked = app
        .shell
        .pick_data
        .as_ref()
        .and_then(|p| p(l, source.text(l), source.extensions()));
    if let (Some(p), Some(d)) = (picked, app.cmd.get_data.as_mut()) {
        d.path = p.display().to_string();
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

fn labelled_text(ui: &mut Ui, label: &str, value: &mut String, width: f32) -> egui::Response {
    ui.horizontal(|ui| {
        let r = ui.add_sized([110.0, 20.0], egui::Label::new(label));
        ui.add(
            egui::TextEdit::singleline(value)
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
    close: &mut bool,
) {
    ui.horizontal_top(|ui| {
        // the sources
        ui.vertical(|ui| {
            ui.set_width(220.0);
            ui.label(RichText::new(l.t("Sources", "Sources")).font(theme::bold(13.0)));
            // the list scrolls, so the dialog (centred, not resizable) stays within the window
            egui::ScrollArea::vertical()
                .id_salt("get-data-sources")
                .animated(false)
                .auto_shrink([false, false])
                .max_height(560.0)
                .show(ui, |ui| {
                    for src in Source::ALL {
                        let on = d.source == src;
                        let r = ui.horizontal(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                            icons::paint(ui.painter(), rect, src.icon(), t.text, false);
                            ui.selectable_label(on, src.text(l))
                        });
                        if r.inner.clicked() && !on {
                            d.source = src;
                            d.problem = None;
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
            if d.source.is_database() {
                sql_fields(ui, &mut d.sql, d.source, l, t, acts);
            } else if d.source.is_cloud() {
                cloud_fields(ui, &mut d.cloud, d.source, l, t, acts);
            } else if d.source.is_url() {
                url_fields(ui, d, l, t, acts);
            } else {
                file_fields(ui, d, l, browse, files, acts);
            }
            if let Some(p) = &d.problem {
                ui.add_space(4.0);
                ui.label(RichText::new(format!("⚠ {p}")).color(t.warn));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if d.busy {
                    ui.spinner();
                }
                let ready = match d.source {
                    s if s.is_database() => {
                        !d.sql.server.trim().is_empty()
                            && (!s.takes_database()
                                || s.database_optional()
                                || !d.sql.database.trim().is_empty())
                    }
                    Source::Snowflake | Source::Databricks => {
                        !d.cloud.server.trim().is_empty() && !d.cloud.warehouse.trim().is_empty()
                    }
                    Source::Web | Source::OData | Source::SharePointFolder | Source::SharePointList => {
                        !d.url.trim().is_empty()
                    }
                    _ => !d.path.trim().is_empty(),
                };
                let ok = !d.busy && ready;
                if widgets::primary(ui, l.t("Connect", "Se connecter"), ok, "").clicked() && ok {
                    acts.push(Act::Connect);
                }
                if ui.button(l.t("Cancel", "Annuler")).clicked() {
                    *close = true;
                }
            });
        });
    });
}

/// A SQL Server, PostgreSQL, MySQL, Db2, Informix, SAP HANA or Hive LLAP database, a Spark or Impala server, one of
/// Azure's or Amazon Redshift: server, database (none for SAP HANA, Exasol, Spark and Impala), an
/// optional SQL statement (not for the Azure PostgreSQL and MySQL, Amazon Redshift, Exasol, Spark,
/// Impala and Hive LLAP functions), Spark's protocol, Hive LLAP's transport or Exasol's encryption,
/// a login (or Impala's anonymous access).
fn sql_fields(ui: &mut Ui, f: &mut SqlForm, source: Source, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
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
        Source::Redshift => l.t(
            "<cluster>.<id>.<region>.redshift.amazonaws.com or <workgroup>.<account>.<region>.redshift-serverless.amazonaws.com, optionally :port (default 5439)",
            "<cluster>.<id>.<région>.redshift.amazonaws.com ou <groupe>.<compte>.<région>.redshift-serverless.amazonaws.com, avec :port en option (5439 par défaut)",
        ),
        Source::Vertica => l.t("host or host:port (default 5433)", "hôte ou hôte:port (5433 par défaut)"),
        Source::ClickHouse => l.t("host or host:port (default 8443)", "hôte ou hôte:port (8443 par défaut)"),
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
        let mut r = labelled_text(ui, l.t("Database", "Base de données"), &mut f.database, 330.0);
        if source.database_optional() {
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
                egui::TextEdit::multiline(&mut f.query)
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
        Source::Postgres | Source::AzurePostgres => l.t("PostgreSQL user", "Utilisateur PostgreSQL"),
        Source::MySql | Source::AzureMySql => l.t("MySQL user", "Utilisateur MySQL"),
        Source::MariaDb => l.t("MariaDB user", "Utilisateur MariaDB"),
        Source::Db2 => l.t("Db2 user", "Utilisateur Db2"),
        Source::Informix => l.t("Informix user", "Utilisateur Informix"),
        Source::Hana => l.t("SAP HANA user", "Utilisateur SAP HANA"),
        Source::Spark => l.t("Spark user", "Utilisateur Spark"),
        Source::Impala => l.t("Impala user", "Utilisateur Impala"),
        Source::HiveLlap | Source::AzureHiveLlap => l.t("Hive LLAP user", "Utilisateur Hive LLAP"),
        Source::Redshift => l.t("Amazon Redshift user", "Utilisateur Amazon Redshift"),
        Source::Vertica => l.t("Vertica user", "Utilisateur Vertica"),
        Source::ClickHouse => l.t("ClickHouse user", "Utilisateur ClickHouse"),
        Source::Exasol => l.t("Exasol user", "Utilisateur Exasol"),
        _ => l.t("SQL Server login", "Identifiant SQL Server"),
    };
    ui.label(RichText::new(heading).font(theme::bold(13.0)));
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
                egui::TextEdit::singleline(&mut f.password.0)
                    .password(true)
                    // an Azure PostgreSQL or MySQL server takes a Microsoft Entra access token
                    // as the password
                    .char_limit(if matches!(source, Source::AzurePostgres | Source::AzureMySql) {
                        16 * 1024
                    } else {
                        128
                    })
                    .desired_width(200.0),
            )
            .labelled_by(r.id)
        })
        .inner;
    if enter(ui, &r) {
        acts.push(Act::Connect);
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
        Source::Redshift => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_POSTGRESQL_USER and BICRAFT_POSTGRESQL_PASSWORD. A database user and its password only: IAM and Microsoft Entra sign-in are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_POSTGRESQL_USER et BICRAFT_POSTGRESQL_PASSWORD. Un utilisateur de base de données et son mot de passe seulement : les connexions IAM et Microsoft Entra ne sont pas prises en charge.",
        ),
        Source::ClickHouse => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_CLICKHOUSE_USER and BICRAFT_CLICKHOUSE_PASSWORD. A user name and its password only, sent in the request's headers over HTTPS; other sign-in methods are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_CLICKHOUSE_USER et BICRAFT_CLICKHOUSE_PASSWORD. Un nom d'utilisateur et son mot de passe seulement, envoyés dans les en-têtes de la requête par HTTPS ; les autres méthodes de connexion ne sont pas prises en charge.",
        ),
        Source::Vertica => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_VERTICA_USER and BICRAFT_VERTICA_PASSWORD. A database user and its password only (SHA-512, MD5 or the password itself inside TLS); Kerberos and OAuth sign-in are not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_VERTICA_USER et BICRAFT_VERTICA_PASSWORD. Un utilisateur de base de données et son mot de passe seulement (SHA-512, MD5 ou le mot de passe lui-même dans TLS) ; les connexions Kerberos et OAuth ne sont pas prises en charge.",
        ),
        Source::AzureSql | Source::AzureSynapse | Source::AzureSqlMi => l.t(
            "Kept in memory for this session only, never in the file. Empty: the login entered before for this server, else BICRAFT_SQLSERVER_USER and BICRAFT_SQLSERVER_PASSWORD. The login goes as typed (login@server is accepted). For a Microsoft Entra sign-in, leave it empty and use Data source settings › Sign in….",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'identifiant déjà saisi pour ce serveur, sinon BICRAFT_SQLSERVER_USER et BICRAFT_SQLSERVER_PASSWORD. L'identifiant part tel que saisi (identifiant@serveur est accepté). Pour une connexion Microsoft Entra, laissez-le vide et utilisez Paramètres de source de données › Se connecter….",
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
        Source::AzureHiveLlap => l.t(
            "Kept in memory for this session only, never in the file. Empty: the user entered before for this server, else BICRAFT_AZUREHIVELLAP_USER and BICRAFT_AZUREHIVELLAP_PASSWORD. The cluster's login and password (HTTP basic authentication over TLS).",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'utilisateur déjà saisi pour ce serveur, sinon BICRAFT_AZUREHIVELLAP_USER et BICRAFT_AZUREHIVELLAP_PASSWORD. L'identifiant et le mot de passe du cluster (authentification HTTP de base dans TLS).",
        ),
        _ =>         l.t(
            "Kept in memory for this session only, never in the file. Empty: the login entered before for this server, else BICRAFT_SQLSERVER_USER and BICRAFT_SQLSERVER_PASSWORD. Windows authentication is not supported.",
            "Gardé en mémoire pour cette session seulement, jamais dans le fichier. Vide : l'identifiant déjà saisi pour ce serveur, sinon BICRAFT_SQLSERVER_USER et BICRAFT_SQLSERVER_PASSWORD. L'authentification Windows n'est pas prise en charge.",
        ),
    };
    ui.label(RichText::new(note).color(t.text_dim));
}

/// A Snowflake account (server, warehouse, optional role and database) or a Databricks warehouse
/// (server hostname, HTTP path, optional catalog), and the access token.
fn cloud_fields(ui: &mut Ui, f: &mut CloudForm, source: Source, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let enter = |ui: &Ui, r: &egui::Response| r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let snow = source == Source::Snowflake;
    let (server, hint) = if snow {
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
    if snow {
        labelled_text(ui, l.t("Role", "Rôle"), &mut f.role, 200.0)
            .on_hover_text(l.t("Optional", "Facultatif"));
    }
    let label = if snow {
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
                egui::TextEdit::singleline(&mut f.token.0)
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
    let note = if snow {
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

/// A Web, OData or SharePoint source: its address (Desktop's From Web, Basic), then the
/// credential and the level it applies to (Desktop's Access Web content).
fn url_fields(ui: &mut Ui, d: &mut GetData, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let label = match d.source {
        Source::OData => l.t("Feed URL", "URL du flux"),
        Source::SharePointFolder | Source::SharePointList => l.t("Site URL", "URL du site"),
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
                egui::TextEdit::singleline(&mut s.0)
                    .password(true)
                    .char_limit(16 * 1024)
                    .desired_width(330.0),
            )
            .labelled_by(r.id);
        });
    };
    match a.method {
        WebMethod::Anonymous => {}
        WebMethod::Basic => {
            labelled_text(ui, l.t("User name", "Nom d'utilisateur"), &mut a.user, 330.0);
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
                "Anonyme : aucun identifiant n'est enregistré ; celui déjà défini pour cette adresse est utilisé.",
            ),
            WebMethod::Bearer => l.t(
                "Paste an access token obtained elsewhere: BIcraft does not run the sign-in. Kept in memory for this session only, never in the file.",
                "Collez un jeton d'accès obtenu ailleurs : BIcraft ne lance pas la connexion. Gardé en mémoire pour cette session seulement, jamais dans le fichier.",
            ),
            _ => l.t(
                "Kept in memory for this session only, never in the file. Windows authentication is not supported.",
                "Gardé en mémoire pour cette session seulement, jamais dans le fichier. L'authentification Windows n'est pas prise en charge.",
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
                            }
                        }
                    });
                });
        });
    }
    if d.source == Source::Csv {
        labelled_text(ui, l.t("Delimiter", "Séparateur"), &mut d.delimiter, 60.0).on_hover_text(l.t(
            "Empty: found from the first line. One character, or tab",
            "Vide : trouvé dans la première ligne. Un caractère, ou tab",
        ));
    }
}

fn navigator(ui: &mut Ui, d: &mut GetData, l: Lang, t: &Tokens, acts: &mut Vec<Act>, close: &mut bool) {
    let busy = d.busy;
    let Some(n) = d.nav.as_mut() else { return };
    ui.label(RichText::new(clip(&n.path, 120)).color(t.text_dim));
    ui.add_space(4.0);
    ui.horizontal_top(|ui| {
        // the items
        ui.vertical(|ui| {
            ui.set_width(250.0);
            labelled_text(ui, l.t("Search", "Rechercher"), &mut n.search, 120.0);
            let needle = n.search.trim().to_lowercase();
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
                    for (i, it) in n.items.iter().enumerate() {
                        if !needle.is_empty() && !it.name.to_lowercase().contains(&needle) {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            let mut on = n.checked.contains(&i);
                            let ok = it.error.is_none();
                            let check = ui.add_enabled(ok, egui::Checkbox::without_text(&mut on));
                            let label = format!("{} {}", l.t("Load", "Charger"), it.name);
                            check.widget_info(|| {
                                egui::WidgetInfo::selected(egui::Role::CheckBox, ok, on, &label)
                            });
                            if check.changed() {
                                if on {
                                    n.checked.insert(i);
                                } else {
                                    n.checked.remove(&i);
                                }
                            }
                            let kind = kind_text(&it.kind, l);
                            let mut text = RichText::new(format!("{}  ({kind})", clip(&it.name, 60)));
                            if it.hidden || !ok {
                                text = text.color(t.text_dim);
                            }
                            let r = ui.selectable_label(n.selected == Some(i), text);
                            let r = match &it.error {
                                Some(e) => r.on_hover_text(format!("⚠ {}", clip(e, 300))),
                                None => r,
                            };
                            if r.clicked() {
                                acts.push(Act::Select(i));
                            }
                        });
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
                        Some(Ok(p)) => preview_grid(ui, p, l, t),
                    }
                }
            }
        });
    });
    if let Some(p) = &d.problem {
        ui.label(RichText::new(format!("⚠ {p}")).color(t.warn));
    }
    ui.add_space(8.0);
    let checked = d.nav.as_ref().map_or(0, |n| n.checked.len());
    ui.horizontal(|ui| {
        if busy {
            ui.spinner();
        }
        let ok = !busy && checked > 0;
        let why = l.t("Tick the items to load.", "Cochez les éléments à charger.");
        if widgets::primary(ui, l.t("Load", "Charger"), ok, if ok { "" } else { why }).clicked() && ok {
            acts.push(Act::Load);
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
            r.on_disabled_hover_text(why)
        };
        if r.clicked() && ok {
            acts.push(Act::Transform);
        }
        if ui.button(l.t("Back", "Retour")).clicked() {
            acts.push(Act::Back);
        }
        if ui.button(l.t("Cancel", "Annuler")).clicked() {
            *close = true;
        }
        if checked > 0 {
            ui.label(
                RichText::new(format!("{checked} {}", l.t("selected", "sélectionné(s)"))).color(t.text_dim),
            );
        }
    });
}

fn kind_text(kind: &str, l: Lang) -> &'static str {
    match kind {
        "View" => l.t("view", "vue"),
        "Query" => l.t("query", "requête"),
        "Sheet" => l.t("sheet", "feuille"),
        "Table" => l.t("table", "tableau"),
        "DefinedName" => l.t("named range", "plage nommée"),
        "File" => l.t("file", "fichier"),
        "List" => l.t("list", "liste"),
        "Record" => l.t("record", "enregistrement"),
        "Folder" => l.t("file list", "liste de fichiers"),
        "Combined" => l.t("files appended", "fichiers ajoutés"),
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
    if p.truncated {
        ui.label(
            RichText::new(format!(
                "{} {PREVIEW_ROWS} {}",
                l.t("The first", "Les"),
                l.t("rows.", "premières lignes.")
            ))
            .color(t.text_dim),
        );
    }
}
