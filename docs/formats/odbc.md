# ODBC connection strings

| | |
|---|---|
| Used for | `Odbc.DataSource` and `Odbc.Query` whose connection string names a driver BIcraft stands in for: SQLite ([sqlite.md](sqlite.md), *As a data source*), SQL Server, PostgreSQL and MySQL, then MariaDB, Snowflake, ClickHouse, Databricks, Spark and IBM Db2, then Impala, Hive, IBM Informix, Exasol, Vertica and SAP HANA (all since 2026-12-15) |
| Code | `crates/data/src/m/odbc_drivers.rs` (the attributes, the driver map), `crates/data/src/m/lib/odbc.rs` (the M functions), `crates/engine/src/get_data.rs` (`source.navigate {kind: odbc}`) |
| Sources | Microsoft Learn: the *ODBC* connector page for Power Query (authentication kinds, the connection string's non-credential properties, the SQL statement), the M reference for `Odbc.DataSource` and `Odbc.Query` (options, the record form), *SQLDriverConnect* (the connection-string grammar, braces, the first of a repeated keyword, `DSN` against `DRIVER`), *DSN and Connection String Keywords and Attributes* of the Microsoft ODBC Driver for SQL Server; psqlODBC's *Configuration* and *Connection options* pages; PostgreSQL's libpq documentation (`sslmode` values); MySQL Connector/ODBC's *Connector/ODBC Connection Parameters* and *Configuring a Connector/ODBC DSN on Windows*; MariaDB's *MariaDB Connector/ODBC Guide* and *Connect with MariaDB Connector/ODBC*; Snowflake's *ODBC configuration and connection parameters*, *Migrating to ODBC driver 4.x* and its Windows and Linux installation pages; ClickHouse's *ODBC Driver* page and the clickhouse-odbc README (its documentation only); Databricks' ODBC *Authentication settings*, *Compute settings*, *Create an ODBC DSN*, *Migrate to the Databricks ODBC Driver* pages and its *Databricks ODBC Connector Install and Configuration Guide*; IBM Db2 11.5's *CLI/ODBC configuration keywords* pages (`Database`, `Hostname`, `Port`, `Protocol`, `Security`) and *Registering ODBC data sources*; Cloudera's *ODBC Connector for Impala* and *ODBC Driver for Apache Hive* install guides (2.9.0) and Simba's *Apache Impala* and *Apache Hive ODBC Connector* install guides (2.10); IBM Informix 14.1's ODBC *connection string keywords* table and data-source specification, and HCL's Client SDK registry entries for Windows; Exasol's *ODBC Driver* page; Vertica 24.4's *ODBC DSN connection properties* and DSN pages (archived copies: docs.vertica.com now redirects to a site that did not render); SAP HANA Client's ODBC *Connect* and *connection properties* pages; Microsoft Learn's Power Query SDK pages *ODBC* (the default navigation table) and *Parameters for Odbc.DataSource* |
| Method | Implemented from those documents; tried against BIcraft's fake SQL Server, PostgreSQL, MySQL (and its MariaDB mode), Snowflake, ClickHouse, Databricks, HiveServer2 (Spark), Db2 servers, then the fake Exasol and SAP HANA servers, the fake PostgreSQL server's Vertica mode, the fake HiveServer2 server (Impala, Hive LLAP) and the fake DRDA server's Informix mode only. Not compared with Desktop (no ODBC driver for these databases was installed on the maintainers' machine) |
| Date | 2026-12-15 |

BIcraft loads no ODBC driver manager or driver. When the connection string names a driver whose
database one of BIcraft's own connectors reads, the ODBC call runs as that connector's M function
would, with the server and database the string names: the same navigation table, folding,
native queries, credentials and privacy level. Any other connection stays an external source,
never run, and its error names the DSN or the driver.

## Attributes

The connection string is a list of `keyword=value` attributes separated by `;`, as
`SQLDriverConnect` reads them:

- A value in braces keeps its `;` and `=`; `}}` inside braces is one `}`. Text after a closing
  brace other than `;` is an error, as is a brace never closed.
- Keywords are compared without regard to case and trimmed; values are trimmed.
- A repeated keyword: the first occurrence wins. A `DSN` (or `FILEDSN`) before `DRIVER` makes the
  string a data source name, which BIcraft does not read; a `DRIVER` first is read as a driver.
- Caps: 8 192 bytes, 128 attributes. A malformed string is a `DataSource.Error` that names the
  attribute by its position only, never by its text (a password may be in it).
- The connection may also be a record (`[driver = "…", server = "…"]`), its fields text or numbers,
  as the M reference allows.

## Drivers

| Driver names (case ignored, braces allowed) | Runs as | Credentials, privacy |
|---|---|---|
| `ODBC Driver 18 for SQL Server`, `17`, `13.1`, `13`, `11`; `SQL Server Native Client 11.0`, `10.0`; `SQL Server` | `Sql.Database(server, database)`; without `Database`, `Sql.Databases(server)` | kind `sqlserver`, the server as written |
| `PostgreSQL Unicode` (psqlODBC's documentation), `PostgreSQL ANSI` and the `(x64)` names its Windows installer registers | `PostgreSQL.Database(server[:port], database)` | kind `postgresql` |
| `MySQL ODBC <version> Driver` (`MySQL ODBC 26.10 Driver` in its documentation), and the older `… Unicode Driver`, `… ANSI Driver` names (MySQL Connector/ODBC) | `MySQL.Database(server[:port], database)` | kind `mysql` |
| `MariaDB ODBC <version> Driver` (`MariaDB ODBC 3.2 Driver`, `3.1` and `3.0` in MariaDB's pages) | `MariaDB.Contents(server[:port], database)`; without a database, `MariaDB.Contents(server[:port])` | kind `mariadb` |
| `Snowflake ODBC` (its 4.x driver), `SnowflakeDSIIDriver` (3.x) | `Snowflake.Databases(server, warehouse, [Role])`, navigated to the `Database` and `Schema` the string names | kind `snowflake`, the server's host |
| `ClickHouse ODBC Driver (Unicode)` (the ANSI driver's name is not in ClickHouse's documentation) | `ClickHouse.Database(host, port, database)`, navigated to that database | kind `clickhouse`, the host |
| `Databricks ODBC Driver`; `Simba Spark ODBC Driver` (its former name) when the host is a Databricks workspace's (`*.databricks.com`, `*.azuredatabricks.net`, `*.databricks.azure.cn`, `*.databricks.azure.us`) | `DatabricksMultiCloud.Catalogs(host, httpPath)` (`Databricks.Catalogs` for `*.azuredatabricks.net`), navigated to the `Catalog` and `Schema` the string names | kind `databricks`, the host |
| `Simba Spark ODBC Driver`, any other host | `ApacheSpark.Tables(host[:port], SparkProtocol.Standard)` | kind `spark` |
| `IBM DB2 ODBC DRIVER` (the client-copy names a Db2 installation registers, `… - DB2COPY1`, were not found in IBM's pages) | `DB2.Database(hostname[:port], database)` | kind `db2` |
| `Cloudera ODBC Driver for Impala`, `Simba Impala ODBC Driver` (and the `32-bit`, `64-bit` names their Linux guides register) | `Impala.Database(host[:port])` | kind `impala` |
| `Cloudera ODBC Driver for Apache Hive`, `Simba Apache Hive ODBC Connector` (the same suffixes; Simba's older `Simba Hive ODBC Driver` name was not confirmed on a current page) | `ApacheHiveLLAP.Database(host:port[/path], schema, HiveProtocol.Standard \| HiveProtocol.HTTP)` | kind `hivellap` |
| `IBM INFORMIX ODBC DRIVER` (no `64-bit` or Linux name is in IBM's or HCL's pages) | `Informix.Database(host:service, database)` | kind `informix` |
| `Exasol Driver`, `Exasol` (the names the examples of Exasol's page write; the Linux name is not documented) | `Exasol.Database(exahost, "Yes")` | kind `exasol`, the host list as written |
| `Vertica` (the `odbcinst.ini` example; the Windows pages say only "Vertica as the driver") | `Vertica.Database(server[:port], database)` | kind `vertica` |
| `HDBODBC`, `HDBODBC32` (SAP HANA's Windows drivers; on Linux the driver is a library path, which BIcraft does not read) | `SapHana.Database(serverNode)` | kind `saphana`, the serverNode as written |
| `SQLite3 ODBC Driver`, `SQLite ODBC Driver`, `SQLite ODBC (UTF-8) Driver`, `Devart ODBC Driver for SQLite` | the file, read by BIcraft ([sqlite.md](sqlite.md)) | a file source |

Keywords each driver maps:

| Driver | Mapped | Accepted, no effect on the rows | Refused, with the reason |
|---|---|---|---|
| SQL Server | `Server` (or `Address`, `Addr`; `tcp:host,port`, `host\instance`), `Database` | `APP`, `WSID`, `Description`, `MultiSubnetFailover`, `ApplicationIntent`, `ConnectRetryCount`, `ConnectRetryInterval`; `Encrypt` `yes`/`no`/`mandatory`/`optional` (BIcraft always encrypts, checking the certificate); `TrustServerCertificate=no`; `Trusted_Connection=no`; `Authentication=SqlPassword` | `Encrypt=strict`; `TrustServerCertificate=yes` (BIcraft trusts a server's certificate only through `BICRAFT_SQLSERVER_TRUST_SERVER_CERTIFICATE` or `BICRAFT_SQLSERVER_CA_FILE`); `Trusted_Connection=yes` and other `Authentication` values (Windows and Entra sign-in) |
| PostgreSQL | `Servername` (psqlODBC's keyword; `Server` also read), `Port`, `Database` | `Description`; `SSLMode` `prefer`, `require`, `verify-ca`, `verify-full` | `SSLMode` `disable`, `allow` (the connector encrypts as `BICRAFT_POSTGRESQL_ENCRYPT` says) |
| MySQL | `Server`, `Port`, `Database` | `Description`; `SSLMode` `PREFERRED`, `REQUIRED`, `VERIFY_CA`, `VERIFY_IDENTITY` | `SSLMode` `DISABLED` (`BICRAFT_MYSQL_ENCRYPT`) |
| MariaDB | `Server` (or `ServerName`), `Port`, `Database` (or `DB`) | `Description`, `NO_PROMPT`; `ForceTLS=1`, `SSLVerify=1` | `ForceTLS=0`, `SSLVerify=0` (`BICRAFT_MYSQL_ENCRYPT`); a server holding `;` (the function reads `server;database`) |
| Snowflake | `Server`, `Warehouse`, `Database`, `Schema`, `Role` (the `Role` option); `Port=443` | `Description`, `tracing`, `application`, `login_timeout`; `authenticator=snowflake` | other authenticators (browser, Okta, OAuth, key pair, access tokens: BIcraft signs in with its own Snowflake token); another port; `Schema` without `Database` |
| ClickHouse | `Host` (or `Server`), `Port`, `Database`; `SSLMode=require` and `Timeout` (the options of the same names) | `Description`; `SSLMode` `prefer`, `allow`; `Proto=https` | `SSLMode=disable`, `Proto=http` (`BICRAFT_CLICKHOUSE_ENCRYPT`); `Url` and `Path` (not read yet) |
| Databricks | `Host`, `Port` (other than 443 written `host:port`), `HTTPPath`, `Catalog`, `Schema` | `Description`, `UserAgentEntry`; `SSL=1`, `ThriftTransport=2`, `AuthMech=3` | `SSL=0`; another transport; `AuthMech` other than 3 (Kerberos, OAuth: BIcraft signs in with its own token); `Schema` without `Catalog` |
| Spark | `Host`, `Port` | the same; `ThriftTransport` 0 or 1 (binary, SASL) | `ThriftTransport=2` and `HTTPPath` (HTTP: run for a Databricks host only); `Catalog`, `Schema` (the default database of unqualified names, which `ApacheSpark.Tables` does not take); `SSL=0`; `AuthMech` other than 3 |
| Db2 | `Hostname`, `Port`, `Database` | `Description`; `Protocol` `TCPIP`, `TCPIP4`, `TCPIP6`; `Security=SSL` (BIcraft's Db2 connector always encrypts) | another protocol or security; `CurrentSchema` and the other keywords |
| Impala | `Host` (or `Server`), `Port` | `Description`; `AuthMech` 0 (no authentication) or 3 (user name and password: BIcraft's credentials decide which), by number or name; `TransportMode` 0, 1, `binary`, `sasl`; `SSL=1` | `SSL=0` (`BICRAFT_IMPALA_ENCRYPT`); the HTTP transport (`TransportMode=2`, `HTTPPath`: `Impala.Database` connects over TCP); other `AuthMech` values (Kerberos, a SASL user name alone, JWT, OAuth, SAML); `Schema` (the default database of unqualified names, which `Impala.Database` does not take); `UseSASL` and the other keywords |
| Hive | `Host`, `Port` (the driver's default 10000 written out whatever the transport), `Schema` (the function's database, `default` without it), `ThriftTransport` 1 (SASL: `HiveProtocol.Standard`, the default) or 2 (HTTP, with `HTTPPath`) | `Description`; `HiveServerType=2`; `AuthMech=3`; `SSL=1` | `ThriftTransport=0` (binary without SASL); `HTTPPath` without the HTTP transport; `HiveServerType=1`; other `AuthMech` values; `SSL=0` (`BICRAFT_HIVELLAP_ENCRYPT`) |
| Informix | `Host`, `Service` (or `Serv`: the port number of the server's DRDA listener, which BIcraft's Informix connector speaks), `Database` (or `DB`) | `Description` (`Desc`); `Server` (`Srvr`, the instance name the driver looks up, not needed for a DRDA connection) | a service name (BIcraft resolves no services); `Client_Locale`, `DB_Locale`, `Options` and the other keywords (`Protocol` is not in IBM's keyword table) |
| Exasol | `EXAHOST` (the connector's server text: hosts, ranges, `/fingerprint`, `:port`) | `Description`; `SSLCertificate=SSL_VERIFY_SERVER` | `SSLCertificate=SSL_VERIFY_NONE` (`BICRAFT_EXASOL_TRUST_SERVER_CERTIFICATE`) or a file (`BICRAFT_EXASOL_CA_FILE`); `EXASCHEMA` (the schema opened after the connection, which `Exasol.Database` does not take); `AUTHMETHOD` and the other keywords |
| Vertica | `Servername` (or `Server`, `Host`), `Port`, `Database` | `Description`, `Label`, `SessionLabel`; `SSLMode` `require`, `prefer`, `verify-ca`, `verify-full` | `SSLMode=disable` (`BICRAFT_POSTGRESQL_ENCRYPT`); `BackupServerNode`, `ConnSettings` and the other keywords |
| SAP HANA | `serverNode` (one `host:port`) | `Description`; `encrypt` true; `sslValidateCertificate` true | several hosts in `serverNode` (BIcraft connects to one); `databaseName` (a tenant reached through the system database: name the tenant's own SQL port instead); `currentSchema` (a session default `SapHana.Database` does not take); `encrypt` false (`BICRAFT_SAPHANA_ENCRYPT`); `sslValidateCertificate` false (`BICRAFT_SAPHANA_TRUST_SERVER_CERTIFICATE`) |

Every other keyword of a mapped driver is refused by name. PostgreSQL, MySQL, Snowflake
(`Warehouse`), Databricks (`HTTPPath`), ClickHouse (`Port`: the driver's default depends on
`Proto`, BIcraft's on its own encryption setting), Db2 (`Database`), Hive (`HTTPPath` with the
HTTP transport: the driver's and HiveServer2's defaults differ), Informix (`Service`, `Database`),
Vertica (`Database`) need the keyword in
parentheses; the error names the one missing. As with SQL Server, accepted encryption keywords
ask for no more than the connector does: it encrypts as its own settings say.

**Credentials.** Learn's ODBC page asks for the user name and password apart from the connection
string, whose Advanced box holds its *non-credential* properties. BIcraft refuses `UID`, `PWD`,
`User`, `Username`, `Password` and `User ID` in the string, and with them the secrets the vendors'
pages list: Snowflake's `token`, `token_file_path`, `passcode`, `priv_key_file`,
`priv_key_file_pwd`, `priv_key_base64`, `priv_key_pwd`, `oauth_client_secret`; the Databricks and
Spark drivers' `Auth_AccessToken`, `Auth_RefreshToken`, `Auth_Client_Secret`, `Auth_JWT_Key_File`,
`Auth_JWT_Key_Passphrase`, `Auth_JWT_Passphrase`, `TokenCachePassPhrase`, `ProxyPWD`; MariaDB's
`SSLKey` and `TLSKeyPwd`; ClickHouse's `PrivateKeyFile`; Db2's `SSLClientKeystoreDBPassword` and
`SSLClientKeystash`; the Impala driver's `JWTString` and the Hive driver's `ClientPrivateKey` and
`ClientPrivateKeyPassword`; Exasol's `EXAUID` and `EXAPWD` (also its OpenID tokens' keyword);
Vertica's `OAuthAccessToken`, `OAuthRefreshToken`, `OAuthClientSecret` and `SSLKeyFile`; SAP HANA's
`UserID`, `sslKeyStore` (it may hold the key itself), `sslKeyStorePassword`, `authenticationX509`,
`authenticationX509Password`, `cseKeyStorePassword`, `clientside_encryption_keystore_password`,
`proxyPassword`, `proxy_password`, `proxyUserName` and `proxy_userid` (SAP's page says the proxy
user name may hold a JWT). The error names the keyword, never its value, and BIcraft signs in with the
mapped connector's credentials (`source.credentials {kind: sqlserver | postgresql | mysql |
mariadb | snowflake | clickhouse | databricks | spark | db2 | impala | hivellap | informix |
exasol | vertica | saphana, server}`, else that connector's
environment variables). The credentials and
the privacy level are keyed by the mapped connector's kind and server, not by the connection
string: the one sign-in serves `Sql.Database` and the ODBC calls to the same server, and
`source.settings` lists the server once, with both functions. Learn does not say how Desktop keys
ODBC credentials.

## Options

| Option | `Odbc.DataSource` | `Odbc.Query` |
|---|---|---|
| `ConnectionTimeout`, `CommandTimeout` | passed to the mapped function (refused for MariaDB and Exasol: `MariaDB.Contents` and `Exasol.Database` take no options record) | passed |
| `HierarchicalNavigation` | passed to `Sql.Database`; `true` refused for PostgreSQL and MySQL | — |
| `CreateNavigationProperties` | accepted (no relationship columns are made) | — |
| `SqlCompatibleWindowsAuth` | accepted (it shapes a Windows sign-in BIcraft does not make) | accepted |
| others (`TableTypes`, …) | refused | refused |

## Navigation and queries

`Odbc.DataSource` is the mapped function's navigation table: `Name`, `Data`, `Schema`, `Item`,
`Kind` (the columns the SQLite case has too); a table is reached as
`Source{[Schema="dbo",Item="Orders"]}[Data]`, and the steps after it fold as they do over the
mapped function. For Snowflake, Databricks and ClickHouse it is the node of the database (or
catalog) and schema the string names, found by `Name` and `Kind` as Desktop's own navigation
steps find them (`Source{[Name="ORDERS",Kind="Table"]}[Data]`); without them, the function's
root. MariaDB's lists the database's tables by `Name` and `Kind`; Spark's is the flat list of
`ApacheSpark.Tables` (`Name`, `Schema`, `Item`, `Kind`). Impala's, Exasol's and Vertica's list
their databases or schemas (`Kind` `Schema`), then the tables; Hive's lists the tables of the
database `Schema` names; SAP HANA's and Informix's are flat lists like SQL Server's.

`Odbc.Query(connection, statement)` runs the statement as `Value.NativeQuery` over that node
would (for Db2, Informix and SAP HANA, as the function's `Query` option): sent as written,
nothing folded over it. It is refused without a database to run it in (SQL Server and MariaDB
without `Database`, Snowflake without `Database`, Databricks without `Catalog`), for ClickHouse,
whose connector runs no native statement, and for Vertica, for which Learn documents none.

Get data's ODBC entry, `source.navigate {kind: odbc, connection_string, query?}`, lists the
tables and views through the mapped connector. Where the node is a flat list (SQL Server with a
database, PostgreSQL, MySQL, Spark, Db2, Informix, SAP HANA) each item is
`Odbc.DataSource(connection_string){[Schema, Item]}[Data]`; where it is a tree navigated by `Name`
and `Kind` (since 2026-12-15, part 3: Snowflake and Databricks without a database or catalog:
database, schema, table; with only a database: schema, table; ClickHouse and MariaDB without a
database: database, table; Impala, Exasol, Vertica: schema, table; a node that lists its tables:
Hive, and the others once their database and schema are named), each item is named by its path
(`SALES.PUBLIC.ORDERS`) and its M takes one `{[Name, Kind]}[Data]` step per level, the steps named
`<name>_<Kind>` as the connectors' own Navigators name them. With a SQL statement there is one
item, `Odbc.Query(connection_string, query)`, or the reason the driver's connector runs none.
SQL Server without a database is still refused (name one). The answer's `credentials` {kind,
server} says where `source.credentials` keeps the sign-in; `source.credentials {kind: odbc, connection_string, user,
password?}` (2026-12-15) stores it there itself, the connection string resolved as the Navigator
resolves it (Snowflake's and Databricks' drivers take a token under their own kind instead). Get
data's *ODBC* entry (2026-12-15) takes the connection string, an optional SQL statement and a
Basic credential (user name, password): Connect runs that `source.credentials` when a user name
is typed, then the Navigator.

**The M and the Navigator's shape were not compared with Desktop.** Learn's SDK page describes
`Odbc.DataSource`'s default navigation table as a hierarchy of catalogs (databases), schemas and
tables, and *Parameters for Odbc.DataSource* says that with `HierarchicalNavigation` false (the
default) each database shows its tables as one flat list; Learn gives no M that navigates it (no
key columns, no step), and Desktop's ODBC Navigator lists what the driver's catalog functions
return. BIcraft's levels are therefore those of the mapped connector's own
navigation table, keyed by `Name` and `Kind`, which the evaluator runs; Desktop's may differ.

**Count.** Desktop's ODBC connector runs any installed driver; BIcraft stands in for sixteen
driver families. ODBC is therefore not counted among the connectors that run (G21).

**Pages not read.** docs.vertica.com redirects to a site that served no page to the tools used on
2026-12-15 (archived 24.4 copies were read instead); Exasol's and Vertica's pages give no Windows
driver name beyond their examples; IBM's and HCL's Informix pages show neither a `64-bit` nor a
Linux driver name, and no `Protocol` keyword; Simba's older Hive driver name was not found on a
current page.
