# Desktop's database connectors against BIcraft's scripted servers

Sources: black-box observation of Power BI Desktop 2.160.1233.0 (Store edition, French interface),
2026-12-14 (two rounds the same day: PostgreSQL, SQL Server, Spark and Impala; then IBM Db2, IBM
Informix, MySQL, Vertica, Starburst and Spark's hierarchical navigation): its Get data dialogs
pointed at BIcraft's own scripted servers on 127.0.0.1, what the servers received (their own
logs), what the Navigator showed, what its dialogs said, and the partition M of the reports
Desktop saved. Only synthetic data; no real database was involved. The DRDA code points named
below were cross-checked against Apache Derby's network server constants (Apache-2.0); no code
was read for anything else.

## Method

`cargo xtask fake-serve KIND --port P [--cred FILE] [--plain] [--sqlam LEVEL] [--cert PEM --key PEM]`
(`xtask/src/fake_serve.rs`) runs one of BIcraft's scripted servers (the `fake` modules of
`crates/postgres`, also as Vertica, `crates/sqlserver`, `crates/hive`, `crates/db2`, as Db2 or
Informix, `crates/mysql` and `crates/trino`, as Starburst) on a loopback port from 18000 to
18199, with a small synthetic catalogue: a
table `sales` (`id` integer, `label` text, `amount` decimal(18,2), `day` date, `ok` boolean;
three rows) and a view `v_sales` in the default schema, and for SQL Server and Spark a table
`events` in a second schema `ops`. The password is generated for the run and written to the
`--cred` file, which the oracle script types into Desktop's credentials dialog; the launcher's
log masks it wherever it would appear. The launcher logs each statement or call the server
saw and, when a connection closes, the client's last bytes, so a message the server does not
answer shows in the log. Desktop was driven through its dialogs (`oracles/packaging-oracle`:
`get-db.ps1` opens Get data › More…, picks the connector and fills its dialog; `ie-dom.ps1`
fills the credentials, ticks the Navigator's items and presses Load; `-Roles … -Key 40` opens a
drop-down such as Spark's protocol, `-Key 39` expands a Navigator folder); the report was then
saved with File › Save as and its tables read with `bicraft-cli convert … --format pbip-tmdl`.

What follows is recorded in `crates/data/tests/desktop/connector_navigator.json`, which the
tests of `crates/hive` (`spark_navigator_writes_what_desktop_wrote`,
`hierarchical_spark_navigator_writes_what_desktop_wrote`,
`impala_navigator_writes_what_desktop_wrote`) and `crates/ui`
(`a_database_item_loads_under_desktops_table_name`) read.

## What Desktop wrote

| Connector | Source step | Item step | Navigator items (as shown) | Table loaded |
|---|---|---|---|---|
| PostgreSQL database | `PostgreSQL.Database("127.0.0.1:18001", "shop")` | `public_sales = Source{[Schema="public",Item="sales"]}[Data]` | `public.sales`, `public.v_sales` (a flat list under `server: database`) | `public sales` |
| SQL Server database | `Sql.Database("127.0.0.1,18002", "shop")` | `dbo_sales = Source{[Schema="dbo",Item="sales"]}[Data]` | `sales`, `v_sales`, `ops.events`: the schema left out for `dbo` | `sales` |
| Spark, protocol Standard | `ApacheSpark.Tables("127.0.0.1:18004", 0, [BatchSize=null, HierarchicalNavigation=null, Implementation=null])` | `default_sales = Source{[Schema="default",Item="sales"]}[Data]` | `sales`, `v_sales`, `ops.events` under a folder `server: 0`: the schema left out for `default` | `sales` |
| Spark, protocol HTTP | `ApacheSpark.Tables("http://127.0.0.1:18005/cliservice", 2, [BatchSize=null, HierarchicalNavigation=null, Implementation=null])` | as Standard | as Standard, under `url: 2` | `sales` |
| Spark, protocol Standard, *Create a hierarchical navigation view* `true` | `ApacheSpark.Tables("127.0.0.1:18016", 0, [BatchSize=null, HierarchicalNavigation=true, Implementation=null])` | `default_Schema = Source{[Name="default",Kind="Schema"]}[Data]`, then `sales_Table = default_Schema{[Name="sales",Kind="Table"]}[Data]` | a folder per database under `server: 0`: `default` (`v_sales`, `sales`), `global_temp` (empty), `ops` (`events`) | `sales` |
| Impala | `Impala.Database("127.0.0.1:18006", [Implementation=null, ConnectionTimeout=null, CommandTimeout=null])` | `default_Schema = Source{[Name="default",Kind="Schema"]}[Data]`, then `sales_Table = default_Schema{[Name="sales",Kind="Table"]}[Data]` | a folder per database (kind `Schema`), its tables and views inside | `sales` |

- No type step follows the navigation: the columns keep the connector's types. For every
  connector the loaded columns were `id` whole number (int64), `label` text, `amount` decimal
  number (double), `day` date/time with the `UnderlyingDateTimeDataType = Date` annotation and
  `ok` true/false, and the preview showed `1 alpha 10.5`, `2 beta -3.25`, `3 gamma 0`.
- The protocol of `ApacheSpark.Tables` is written as its number, not as `SparkProtocol.Standard`
  or `SparkProtocol.HTTP`, and the options record lists every advanced option of the dialog,
  `null` when left empty; Impala's likewise.
- The table is named after the item as the Navigator shows it, a dot turned into a space
  (`public.sales` became `public sales`); a name already taken gets ` (2)`, ` (3)`…
- The Navigator lists views before tables.
- The Get data gallery of this version has no Hive LLAP entry (211 connectors listed); it was
  not tried.
- Spark's *Create a hierarchical navigation view* option is typed as text (`true`) and written as
  `HierarchicalNavigation=true`; a database is then a `Schema`, as for Impala. The folder
  `global_temp` came from Desktop's side: the fake's `GetSchemas` answered `default` and `ops`
  only (Spark's database of global temporary views; empty here).

## What the drivers sent

Read from the scripted servers' logs, never from the drivers.

- **PostgreSQL.** Startup with `client_encoding` UTF8 and `application_name` `Mashup Engine`;
  SCRAM-SHA-256 sign-in. The driver reads `server_version` as a number: the server's
  `ParameterStatus` must hold one (the fake now sends `16.4`). It first loads the server's
  types (a query over `pg_type` joined with `pg_namespace`, then the fields of composite types
  and the labels of enums), reads `information_schema.character_sets`, resets the connection
  with a simple-query `DISCARD ALL` (answered by `CommandComplete` alone), then lists
  `INFORMATION_SCHEMA.tables` outside `information_schema` and `pg_catalog`. For a ticked item it
  reads `INFORMATION_SCHEMA.columns`, the foreign keys pointing at the table and its primary and
  unique keys, then previews with `select "$Table"."id" as "id", … from "public"."sales"
  "$Table" limit 200`; Load runs the same without the limit. Statements go through the
  extended protocol with `Describe` of the portal (answered by a `RowDescription` in the
  `Bind`'s formats, with no `ParameterDescription`). Desktop checks the server certificate
  against the system store and offers no exception: the run unticked the credentials dialog's
  *Encrypt connection* box; when the server then refuses TLS, Desktop asks before connecting
  unencrypted.
- **SQL Server.** `PRELOGIN` asks for encryption; when the certificate is not trusted Desktop
  offers to connect unencrypted, and the retry's `PRELOGIN` says `ENCRYPT_OFF`: the server
  answers `ENCRYPT_OFF`, TLS protects `LOGIN7` alone, and the session continues in clear text
  (the fake now answers that way when started with `--plain`). `LOGIN7` names the application
  `Mashup Engine`. Then a query of the server's version, edition, whether it is a cloud service
  and whether it supports UTF-8 collations (four columns), the table list from
  `INFORMATION_SCHEMA.TABLES` joined with `sys.objects` and extended properties (seven columns),
  the routines from `INFORMATION_SCHEMA.ROUTINES`, the columns from `sys.objects` and
  `sys.columns`, the indexes (`sys.indexes`) and foreign keys (`sys.foreign_key_columns`) of a
  ticked item, then `select top 200 [$Table].[id] as [id], … from [dbo].[sales] as [$Table]`;
  Load runs it without `top`.
- **Spark.** SASL `PLAIN` sign-in whose response frame carries the status `OK` (2), where
  BIcraft's own client sends `COMPLETE` (5); the fake now takes both. `OpenSession`, two
  `GetInfo` calls (the server's name and version), a `set -v` statement (the fake answers it
  with no rows), `GetTables` with the schema pattern `%`; for an item, `DESCRIBE default.sales`
  and `GetColumns`, then `SELECT C_….`id` AS C_43, … FROM `default`.`sales` C_… LIMIT 200`, the
  table aliased by its hexadecimal name and the columns by short names; Load without the limit.
  Over HTTP the same calls go in POST bodies with basic authentication; the dialog takes an
  `http://` URL and Desktop connects without TLS.
- **Impala.** Several sessions at once; each runs `USE` of a database named
  `MicrosoftDataMashup` and a GUID, `GetInfo`, `SHOW DATABASES`, `GetTables`; for an item,
  ``DESCRIBE `default`.`sales` ``, an `EXPLAIN SELECT …` of the preview, then
  `select top 200 `id`, … from `default`.`sales``; Load sends `EXPLAIN SELECT …` and the select
  without `top`. Its credentials dialog has its own *Encrypt connection* box per method
  (anonymous, Windows, database), unticked for the run.

- **Spark, hierarchical.** As above, then `GetSchemas` for the folders and, when one is
  expanded, `GetTables` with that database as the schema pattern; an item's preview and Load as
  in the flat list.
- **IBM Db2.** The dialog's *Driver* advanced option offers IBM and *Microsoft Corporation
  (requires .NET 4.8 or later)*; with no IBM client installed the Microsoft one is chosen, and
  errors name it *Microsoft Db2 Client*. The credentials dialog offers Windows or database
  sign-in and an *Encrypt connection* box: ticked, the client opens with a TLS `ClientHello`, and
  against a server without TLS Desktop asks before connecting unencrypted. Then DRDA on the bare
  connection: `EXCSAT` asking for the SQL application manager at level 11 (agent 7, relational
  database 7, security manager 9, TCP/IP 8, Unicode manager CCSID 1208), `ACCSEC` with security
  mechanism 3 (user id and password), `SECCHK`, `ACCRDB` with the database in upper case
  (`SHOP`), the representation `QTDSQLX86` and the product id `MSDRDAAR`; a first connection
  then sends `RDBRLLBCK` (rollback, code point 0x200F) and closes. The client refuses a server
  that answers level 7 (*The SQLAM manager doesn't support this manager level: 7*, SQLCODE -343);
  it accepts 8 and 11. Its first statement is `PRPSQLSTT` of `SELECT SCHEMANAME FROM
  SYSCAT.SCHEMATA ORDER BY SCHEMANAME` in package `NULLID.MSCS001` (consistency token
  `50000003`, section 1), asking for the extended output description (`TYPSQLDA` 4), with an
  unknown parameter 0x2107 of eight bytes. Answered with the fake's level-7 description, the
  client waits and never opens the query; answered with an SQL error, it reports its own
  *SQL error occurred* (SQLCODE -372) instead of the fake's SQLCODE: it does not read level-7
  layouts at the levels it accepts. So no Navigator was reached and no M recorded.
- **IBM Informix (preview connector).** The same Microsoft client (*Microsoft Informix Client*),
  dialog and sign-in; it also sends the database name in upper case, so a server keeping the
  case answers *The host resource could not be found* (SQLCODE -360). Its first statements are
  `CALL SYSIBM.SQLTABLES (?, ?, ?, ?, ?)`, then, refused, `SELECT '' AS TABLE_CAT,
  RTRIM(TABSCHEMA) AS TABLE_SCHEM, RTRIM(TABNAME) AS TABLE_NAME, RTRIM(TYPE) AS TABLE_TYPE,
  RTRIM(REMARKS) AS REMARKS FROM SYSCAT.TABLES WHERE TYPE = 'ALIAS,NICKNAME,SYNONYM,TABLE,VIEW'
  ORDER BY … FOR FETCH ONLY`: Db2's catalogue, even for Informix. It stopped where Db2 did.

## Not observed

- **Amazon Redshift**: its driver insists on TLS (`Cannot enable SSL … server has not enabled
  SSL` against a server without it) and rejects the fake's test certificate (`certificate verify
  failed`); trusting the test certificate would need a change to Windows' certificate store, not
  made. A second attempt on 2026-12-15 (maintainer's approval of 2026-12-14, for that run only):
  `fake-serve redshift --cert PEM --key PEM` served a certificate for `127.0.0.1` and `localhost`
  made for the run by a throwaway CA (OpenSSL's `s_client -starttls postgres` verified the
  chain), and the CA alone was to go into the current user's trusted root store. Adding a root
  there makes Windows ask the user to confirm; the prompt was raised twice and
  not answered, so nothing was imported, Desktop was not started and the CA and
  server keys were deleted. Still not observed; the next attempt needs someone at the machine to
  accept the prompt.
- **Hive LLAP**: no entry in this version's gallery.
- **IBM Db2 and Informix** past the first statement (see above): the fake speaks DRDA's level-7
  layouts, and the public DRDA volumes at hand (The Open Group, 1998 editions) predate level 8,
  so the layouts of levels 8 to 11 that the Microsoft client reads were not written.
- **MySQL**: Desktop says the connector needs additional components to be installed (its .NET
  driver does not ship with Desktop and is not installed here).
- **Vertica**: *The driver « {Vertica} » is not installed on the host* after the credentials.
- **Starburst**: after a notice that the connector relies on a third-party service, a host,
  port and credentials (password, with an *Encrypt connection* box; Kerberos, JWT, OAuth),
  nothing reached the fake's port; Desktop reported an empty ODBC error record (*field
  « OdbcErrors » not found*).
- **Teradata, SAP HANA, Snowflake, ClickHouse, Exasol, MariaDB, Databricks**: not tried. BIcraft
  has no Teradata or Snowflake fake (Snowflake's tests run a plain-HTTP stand-in of their own, not
  a server `fake-serve` can start with TLS); HANA, ClickHouse, Exasol and MariaDB need drivers this
  machine does not have, as MySQL's and Vertica's; Databricks has no fake.
- Options typed in the dialogs other than Spark's hierarchical view, native SQL statements,
  DirectQuery.
- Which names the Navigator's `Name` column holds: the item names above are what the Navigator
  drew, which BIcraft takes as that column.

## What BIcraft does with it

- `navigate::spark_source` and `navigate::impala_source` (`crates/data/src/m/navigate.rs`) write
  the source steps above; `navigate::impala` writes `<database>_Schema` steps with
  `Kind="Schema"`.
- The Spark connector names a table of `default` by its name alone, the SQL Server connector a
  table of `dbo` (`flat_name` in `crates/hive` and `crates/sqlserver`); Impala lists its
  databases as `Schema` and still finds one asked as `Kind="Database"`, the form BIcraft wrote
  before; `ConnectionTimeout=null` and `CommandTimeout=null` are accepted.
- The Navigator dialog names the table of an item of a database's flat list (reached by
  `{[Schema=…,Item=…]}`) with its dots turned into spaces (`table_names` in
  `crates/ui/src/get_data.rs`).
- `navigate::spark` with `hierarchical` writes Desktop's hierarchical Spark query, and the Spark
  connector lists a hierarchical server's databases as `Schema` (`source.navigate {kind: spark,
  hierarchical: true}`; Get data's *Spark* entry keeps the flat list).
- The Navigator dialog names the table of an item of a hierarchical Navigator (Impala's
  `default.sales`) after the table alone (`sales`), the name its query's last `{[Name=…]}` step
  navigates to (`table_names` in `crates/ui/src/get_data.rs`).
- The Navigator dialog draws a hierarchical Navigator's items (those whose query navigates by
  `{[Name=…]}` more than once) as a tree, a closed folder per database or catalog (and schema,
  for three levels) holding its tables under their own names (`crates/ui/src/nav_tree.rs`);
  flat `{[Schema=…,Item=…]}` lists stay flat. See the next section.

## Desktop's hierarchical Navigator against BIcraft's

Desktop draws a hierarchical source (Impala, Spark with the hierarchical view) as a tree: one root
folder for the source (`server: 0`, with its count of children, `[3]`), one folder per database
(Desktop's *Schema*), collapsed until opened, each listing its views and tables with their own
names (`v_sales`, `sales`) and its count once expanded (`default[2]`). A folder is opened with
its triangle or the right arrow key, and it is listed from the server only then (one
`GetTables` per folder opened). Only leaves have check boxes; the search box searches the folders
already expanded only.

BIcraft's Navigator draws the same tree from the items `source.navigate` lists: a folder per
database (its path shown above the list, no root folder of its own), closed at first, its tables
and views inside under their own names, in the order the source listed them, each with its check
box. Its differences, BIcraft's own choices: every database is listed at once (one
`source.navigate`), so a folder's row shows how many of its tables are checked, of how many,
before it is opened; the search box finds tables in closed folders too and opens the folders that
hold them, hiding the others. The arrows move between the rows, Right and Left open and close a
folder (Right on an open folder enters it, Left on a table goes back to its folder), Space checks
a table and Enter previews it; each row is a tree item in the accessibility tree, a folder with
its expanded state, a table with its checked state. The query each item writes and the name its
table loads under are the same as with the flat list (G58).
