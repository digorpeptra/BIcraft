# Amazon Athena connector (`crates/athena`)

Status: implemented 2026-12-16 (G21). **It has not been tried against real Athena or compared
with Power BI.** No AWS account was available. The API is implemented from the sources below, and
the connector is tested only against the scripted HTTP server of `crates/athena/src/fake.rs`, which
checks every request's signature on its own.

It runs `AmazonAthena.Databases(DSN, role [, options])`, the function of Power Query's *Amazon
Athena* connector, in BIcraft's Power Query evaluator. It reads the DSN's settings, then talks to
Athena's public API (the AWS JSON 1.1 protocol over HTTPS, each request signed with AWS Signature
Version 4 by `crates/sigv4`). It loads no ODBC driver. It is opt-in like the other connectors
([data-sources.md](data-sources.md), *Connectors*): it runs only for
`allow_connectors: ["amazonathena"]` (CLI `--allow-connector amazonathena`).

**Sources.**

- Microsoft Learn, *Amazon Athena* (Power Query connector page): the function
  `AmazonAthena.Databases(DSN, role, options)` with one required argument, the DSN of an Athena
  ODBC driver; `role` is the role used when signing in through Microsoft Entra ID; no option is
  documented; the Navigator shows the catalog, its databases and their tables; authentication is
  Microsoft Entra ID or the data source configuration (the DSN's own).
- AWS documentation:
  - the *Amazon Athena API Reference*: *ListDataCatalogs*, *ListDatabases*,
    *ListTableMetadata*, *StartQueryExecution*, *GetQueryExecution*, *GetQueryResults*,
    *StopQueryExecution*, their request limits (page sizes, name lengths, the query's 262 144
    bytes, the client request token's 32 to 128 characters, `NextToken`'s 1 024), the query states
    and *Common Errors*;
  - the AWS JSON 1.1 protocol (`POST /`, `Content-Type: application/x-amz-json-1.1`,
    `X-Amz-Target: AmazonAthena.<Operation>`, errors as `__type` and `message`);
  - *Signature Version 4 for API requests* (see [amazon-s3.md](amazon-s3.md) for `crates/sigv4`);
  - the Athena ODBC 2.x driver's *Main connection parameters* and *IAM credentials* pages, for the
    DSN keys;
  - Athena's *Data types* page, for the type names.
- The ODBC conventions for where DSNs live: the registry's `ODBC.INI` keys on Windows, `odbc.ini`
  files elsewhere.

## The DSN

BIcraft reads the DSN named by the first argument, case-insensitively:

1. the file `BICRAFT_AMAZON_ATHENA_ODBC_INI` names, when set (it replaces every other place);
2. on Windows, `HKCU\Software\ODBC\ODBC.INI\<dsn>`, then `HKLM\SOFTWARE\ODBC\ODBC.INI\<dsn>`
   (only the keys below are read);
3. elsewhere, `$ODBCINI`, `~/.odbc.ini`, on macOS `~/Library/ODBC/odbc.ini`,
   `$ODBCSYSINI/odbc.ini`, `/etc/odbc.ini`, on macOS `/Library/ODBC/odbc.ini`. A file is at most
   1 MiB; a value at most 16 KiB.

| Key | Use |
|---|---|
| `AwsRegion` | Required; the endpoint is `athena.<region>.amazonaws.com` |
| `Catalog` | The catalog the queries run in; default `AwsDataCatalog` (at most 256 characters) |
| `Schema` | The database the queries run in; default `default` (at most 128 characters) |
| `Workgroup` | Default `primary`; 1 to 128 letters, digits, `.`, `_` or `-` |
| `S3OutputLocation` | Optional `s3://` URI of at most 1 024 bytes, sent as the query's output location |
| `AuthenticationType` | `IAM Credentials` is the only kind BIcraft runs; others are refused by name |
| `UID`, `PWD`, `SessionToken` | The access key id, the secret and the optional session token |
| `EndpointOverride` | Another endpoint, an `https://` URL (BIcraft's reading of the driver's key; its name is not checked against the driver) |

A DSN name is 1 to 255 characters without control characters or `[]{}(),;?*=!@\`. An error about
the DSN names the key, never the value of `PWD` or `SessionToken`.

**Arguments.** A non-null `role` is refused, with the reason that Learn ties it to Microsoft Entra
ID sign-in, which BIcraft does not run for AWS. An `options` record is refused if it has any
non-null field.

## Requests

Every call is a `POST /` with the JSON body of the operation. Its signed headers are
`content-type`, `host`, `x-amz-date`, `x-amz-target`, and `x-amz-security-token` when the key
carries a session token; the payload hash is the SHA-256 of the body. There is no proxy and no
redirect; `http://` endpoints are refused unless `BICRAFT_AMAZON_ATHENA_ENCRYPT=0`.

| Step | Operation | Read |
|---|---|---|
| catalogs | `ListDataCatalogs` (`MaxResults` 50) | `DataCatalogsSummary[].CatalogName`, `NextToken` |
| databases | `ListDatabases` (`CatalogName`, `MaxResults` 50) | `DatabaseList[].Name`, `NextToken` |
| tables | `ListTableMetadata` (`CatalogName`, `DatabaseName`, `MaxResults` 50) | `TableMetadataList[]` (`Name`, `TableType`, `Columns[]` with `Name` and `Type`), `NextToken` |
| query | `StartQueryExecution` (`QueryString`, `ClientRequestToken` of 32 random hex digits, `QueryExecutionContext` with the catalog and database, `WorkGroup`, `ResultConfiguration.OutputLocation` when the DSN has one) | `QueryExecutionId` |
| wait | `GetQueryExecution`, every 200 ms doubling up to 5 s | `Status.State`, `Status.StateChangeReason`, `Status.AthenaError.ErrorMessage` |
| rows | `GetQueryResults` (`MaxResults` 1 000) | `ResultSet.ResultSetMetadata.ColumnInfo[]` (`Name`, `Type`), `ResultSet.Rows[].Data[].VarCharValue`, `NextToken` |
| give up | `StopQueryExecution` | nothing (best effort) |

- The first row of the first result page is dropped when it repeats the column names, as Athena
  sends a `SELECT`'s header row.
- A cell with no `VarCharValue` is null.
- A query that ends `FAILED` or `CANCELLED` is a catchable `DataSource.Error` quoting Athena's
  reason.

## Navigation

`AmazonAthena.Databases(dsn)` gives the catalogs (`Name`, `Data`, `Kind` `Database`); a catalog's
`Data` its databases (`Kind` `Schema`); a database's `Data` its tables (`Kind` `Table`, or `View`
for `VIRTUAL_VIEW`). This is BIcraft's reading of ODBC's hierarchical navigation. Learn shows only
the levels, and the shape has not been compared with Power BI.

## Types

| Athena type | M type |
|---|---|
| `varchar`, `string`, `char` | text |
| `boolean` | logical |
| `tinyint`, `smallint`, `int`, `integer`, `bigint` | Int64 |
| `double` | number |
| `float`, `real` | Single |
| `decimal(p, s)` | decimal |
| `date` | date |
| `timestamp` | datetime |
| `unknown` (a null literal) | any |

A result column of `time`, `timestamp with time zone`, `interval`, `varbinary` or `binary`,
`array`, `map`, `row` or `struct`, `json`, `uuid`, `ipaddress` or a sketch type is refused, with
an error naming the column and its type. Table metadata lists those columns as `any`.

## Folding

A table read folds its column selection, `Table.SelectRows` filters, sorts (`ASC NULLS FIRST`,
`DESC NULLS LAST`) and `Table.FirstN` into one `SELECT` with Athena's quoting (`"name"`, `'text'`
with `''`, `DATE '…'`, `U&'…'` for text with a NUL). Groups and joins are not folded; they run in
BIcraft over the rows read. There is no `Value.NativeQuery`.

## Errors and bounds

- Athena's error `__type` (without its `namespace#` prefix) and message are quoted.
  - `UnrecognizedClientException`, `InvalidSignatureException`, `SignatureDoesNotMatch`,
    `IncompleteSignature`, `ExpiredTokenException`, `AccessDeniedException`, `NotAuthorized`,
    `InvalidClientTokenId`, and any 401 or 403, are credential errors that name
    `source.credentials {kind: amazonathena}`.
  - `InvalidRequestException`, `MetadataException` and `ResourceNotFoundException` are catchable
    `DataSource.Error`s.
  - Others are network errors.
- A request has 15 s to connect and 5 minutes in all; a query at most 30 minutes and 10 000
  polls, after which `StopQueryExecution` is sent and the call fails.
- An answer page is at most 32 MiB, a text at most 64 KiB, a result at most 10 000 columns and the
  evaluator's row cap. A listing is at most 2 000 pages and 100 000 items; a result at most
  1 000 000 pages. A `NextToken` sent back twice is an error.
- The secret access key and the session token are never logged, returned or shown in an error:
  every error passes through `AccessKey::scrub`, and the DSN's and `AccessKey`'s `Debug` hide
  them.

## Engine

- The access key comes from, in order:
  1. `source.credentials {kind: amazonathena, dsn, access_key_id, secret_access_key,
     session_token?}`, kept in memory for the session by DSN; `clear: true` forgets it; without
     a `kind`, a call that names `dsn` is taken as kind `amazonathena`;
  2. `BICRAFT_AMAZON_ATHENA_ACCESS_KEY_ID`, `_SECRET_ACCESS_KEY` and `_SESSION_TOKEN`;
  3. the DSN's own `UID`, `PWD` and `SessionToken` with `AuthenticationType=IAM Credentials`.
- `BICRAFT_AMAZON_ATHENA_CA_FILE` adds roots; `BICRAFT_AMAZON_ATHENA_TRUST_SERVER_CERTIFICATE=1`
  trusts any certificate (tests only).
- Privacy levels (`source.privacy {kind: amazonathena, source: dsn}`) and Data source settings key
  a source by its DSN.
- `source.navigate {kind: amazonathena, dsn}` lists the catalogs' databases' tables; each item's
  `m` is the call followed by the navigation steps.
- Preview and load with `allow_connectors: ["amazonathena"]`.
- Get data's *Amazon Athena* entry (2026-12-16) takes a DSN and an optional access key (its id,
  secret and session token), which Connect stores through `source.credentials {kind:
  amazonathena, dsn}` before `source.navigate`; Data source settings change or clear the key.
  Tested with egui_kittest against the fake endpoint (`crates/ui/src/tests/get_data_service_ui_tests.rs`).

## Not done

- Real Athena, and a comparison with Power BI (the Navigator's shape and M, the types).
- `role` and Microsoft Entra ID sign-in; the driver's other authentication types (profiles,
  instance roles, SAML and OAuth providers); Lake Formation.
- `varbinary`, `time`, `timestamp with time zone`, intervals and the complex types.
- Group and join folding, `Value.NativeQuery`.
- The Windows registry path is not covered by an automated test (the tests use an `odbc.ini`).
