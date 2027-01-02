# Azure Blob Storage, Data Lake Storage Gen2, Table Storage and HDInsight (HDFS) connector (`crates/azstorage`)

Status: implemented 2026-12-14 (G21); Get data's entries and shared access signatures
2026-12-14; Azure Table Storage, `HdInsight.*`, Data Lake's `Date created` and Data source
settings' credential kinds 2026-12-15. **It has not been tried against a real storage account.**
The Storage REST API is implemented from the sources below and tested against the scripted HTTP server of
`crates/azstorage/src/fake.rs` and, for blobs and tables, against Azurite, Microsoft's own storage emulator
(2027-01-01, `crates/azstorage/tests/real_storage.rs`, `oracles/real-servers/azurite.sh`): Shared Key of both services, blobs
whose names a path and a signature have to encode, and 1,050 typed entities over two pages.

It runs these functions in BIcraft's Power Query evaluator:

- `AzureStorage.Blobs(account [, options])`, the Azure Blob Storage connector;
- `AzureStorage.DataLake(endpoint [, options])`, the Azure Data Lake Storage Gen2 connector;
- `AzureStorage.BlobContents(url [, options])` and `AzureStorage.DataLakeContents(url [, options])`;
- `AzureStorage.Tables(account [, options])`, the Azure Table Storage connector;
- `HdInsight.Containers(account)`, `HdInsight.Contents(account)` and `HdInsight.Files(account,
  containerName)`, over the Blob service of an HDInsight cluster's storage account;
- `OneLake.Contents(path [, options])`, the OneLake Files connector, over OneLake's Data Lake
  Storage compatible endpoint (2026-12-16, [below](#onelake-files)).

The connector reads over HTTPS unless the caller turns encryption off, and authorizes each
request with the account key (Shared Key), a Microsoft Entra access token, a shared access
signature (SAS), or nothing (anonymous). It is opt-in like the other connectors ([data-sources.md](data-sources.md),
*Connectors*): it runs only for `allow_connectors: ["azurestorage"]` (CLI `--allow-connector
azurestorage`).

**Sources.** Microsoft Learn: the Power Query M function reference pages of the five
`AzureStorage.*` functions (signatures, the options `BlockSize`, `RequestSize`,
`ConcurrentRequests`, `HierarchicalNavigation`, and `Timeout` for `AzureStorage.Tables`) and of
`HdInsight.Containers`, `HdInsight.Contents` and `HdInsight.Files` (signatures, no options; a row
per container, or per blob file of a container); the connector pages *Azure Blob Storage*, *Azure
Data Lake Storage Gen2*, *Azure Table Storage* and *Azure HDInsight (HDFS)* (authentication
kinds, the account and URL forms, limitations; *Shared access signature (SAS)* among Blob
Storage's and Data Lake Storage Gen2's authentication kinds, *Account key* only for Table
Storage, whose limitations also speak of Microsoft Entra authentication, *Anonymous* and *Account
key* for HDInsight (HDFS); "don't add the name of the table to the URL"); *Grant limited access
to data with shared access signatures* and *Create a service SAS* (the token appended to the
resource's URI, `?` not part of it; `spr`); the Storage REST API pages *List Containers*, *List
Blobs*, *Get Blob*, *Path - List*, *Query Tables*, *Query Entities*, *Query timeout and
pagination*, *Payload format for Table service operations*, *Setting the OData data service
version headers*, *Understanding the Table service data model*, *Authorize with Shared Key* (the
Table service's string to sign), *Authorize with Microsoft Entra ID*, *Versioning for Azure
Storage*, *Status and error codes* and *Table service error codes*. Data Lake's `creationTime`:
the Data Lake Storage OpenAPI description in Azure/azure-rest-api-specs (MIT), whose `Path` has
`creationTime` (a string) from version 2020-06-12, and the Azure SDK for Python (MIT,
`azure-storage-file-datalake`, its `_filetime_to_datetime`), which reads it as a Windows file
time in decimal, `0` meaning none; Learn's *Path - List* page does not list it. No Power BI
Desktop observation: the tables' columns and the Navigator's M are not compared with Desktop.

## The functions

| Function | Returns |
|---|---|
| `AzureStorage.Blobs(account)` | The account's containers: `Name`, `Data` (the container's blobs, listed when used) |
| a container's `Data` | One row per blob: `Content` (binary, read when used), `Name` (the blob's whole name, `2026/eu/sales.csv`: blob storage has no folders), `Extension` (lower case, with its dot), `Date accessed` (null), `Date modified` (`Last-Modified`), `Date created` (`Creation-Time`), `Attributes` (`Content Type`, `Kind`, `Size`, `Directory`), `Folder Path` (the container's URL with a trailing `/`) |
| `AzureStorage.DataLake(url)` | The files under the URL's folder, recursively: the same columns, `Name` the file's name and `Folder Path` its folder's URL with a trailing `/`; `Date created` from `creationTime` (a Windows file time in decimal: 100-nanosecond intervals since 1601-01-01 UTC; `0`, absent or unreadable: null; an RFC 1123 date is read too) |
| `AzureStorage.DataLake(url, [HierarchicalNavigation = true])` | One folder level, folders first: a folder's `Content` is the next level's table (`Kind` `Folder`, `Directory` true), a file's its bytes |
| `AzureStorage.BlobContents(url)`, `AzureStorage.DataLakeContents(url)` | The bytes of the blob or file at the URL |
| `AzureStorage.Tables(account)` | The account's tables: `Name`, `Data` (the table's entities, read when used) |
| a table's `Data` | One row per entity: `PartitionKey`, `RowKey` (text), `Timestamp` (a UTC datetime, to 100 ns), `Content` (a record of the entity's other properties, in the answer's order, typed as below) |
| `HdInsight.Containers(account)`, `HdInsight.Contents(account)` | The storage account's containers, as `AzureStorage.Blobs` lists them (`Name`, `Data`) |
| `HdInsight.Files(account, containerName)` | The container's blobs: the columns of a container's `Data` above |

Learn documents neither table's columns for Azure Table Storage ("a row for each table … a link
to the azure table"): `Name`/`Data` and the four entity columns are BIcraft's, chosen so that a
query expanding the `Content` record column (`Table.ExpandRecordColumn`) runs; whether Desktop's
`Content` also carries `PartitionKey`, `RowKey` and `Timestamp` is unchecked. Learn's
`HdInsight.Contents` text is the same as `HdInsight.Containers`', so both list the containers.

An entity's property is typed by its `<name>@odata.type` annotation (Learn, *Payload format for
Table service operations*): `Edm.Int64` (a JSON string) and `Edm.Int32` as whole numbers,
`Edm.Double` as a number (`NaN`, `Infinity`, `-Infinity` written as strings), `Edm.DateTime` as a
UTC datetime to 100 ns (the service writes seven decimals), `Edm.Binary` (base64) as a
binary, `Edm.Guid` and `Edm.String` as text, `Edm.Boolean` as a logical. Without an annotation the
JSON type decides (Learn: `Edm.Int32`, `Edm.Double`, `Edm.Boolean` and `Edm.String` are not
annotated): a number without a fraction is a whole number, with one a double. A value that is not
of its annotated type, an unknown type or a nested value makes the page unreadable (an error,
never a wrong type).

The account argument is a name (`contoso`: `https://contoso.blob.core.windows.net`, `.dfs.`
for Data Lake, `.table.` for Table Storage) or a URL. `AzureStorage.Tables` takes the account
without a table's name (Learn), and the option `Timeout` (a duration, 1 s to 24 h: the longest
time one request may take); another option is refused. `HdInsight.*` take no options;
`HdInsight.Files`' container is one name. `AzureStorage.Blobs` takes the account only (Learn: container
level connections are not supported); `AzureStorage.DataLake` needs a filesystem in the URL
(`https://<account>.dfs.core.windows.net/<filesystem>[/<folder>]`). A URL on an IP address or
`localhost` names the account in its first path segment (`http://127.0.0.1:10000/<account>`), as
the storage emulator is addressed. A URL with a query string is refused: a shared access
signature is entered as the account's credential, not in the URL. `BlockSize`, `RequestSize` and `ConcurrentRequests` are accepted (positive whole
numbers) and change nothing: BIcraft reads one request at a time. Another option is refused.

The `Content` of each row is read with one GET when a step uses it, so the file functions work on
it as on a local folder's files: `Csv.Document(Files{[Name="sales.csv"]}[Content])`, Excel,
Parquet, JSON.

## Requests

| What | Request |
|---|---|
| Containers | `GET /?comp=list[&marker=…]`, paged by the answer's `NextMarker` |
| Blobs | `GET /<container>?restype=container&comp=list[&marker=…]` (flat), paged by `NextMarker`; `<Name Encoded="true">` names percent-decoded; entries with `ResourceType` `directory` (accounts with a hierarchical namespace) left out |
| Data Lake paths | `GET /<filesystem>?resource=filesystem&recursive=true\|false[&directory=…][&continuation=…]`, paged by the `x-ms-continuation` header; `isDirectory` and `contentLength` read whether written as JSON values or as text |
| Contents | `GET /<container>/<path>` |
| Tables | `GET /Tables[?NextTableName=…]`, paged by the `x-ms-continuation-NextTableName` header |
| Entities | `GET /<table>()[?NextPartitionKey=…&NextRowKey=…]`, paged by the `x-ms-continuation-NextPartitionKey` and `-NextRowKey` headers (`NextRowKey` may be absent); a page may be empty and still continue (Learn) |

Every request carries `x-ms-date` and `x-ms-version: 2021-12-02` (a version that lists
`Creation-Time` and `creationTime` and accepts bearer tokens). Paths are percent-encoded segment by segment.
Table requests name `x-ms-version: 2019-02-02` (JSON answers from 2015-12-11, bearer tokens from
2017-11-09), ask `Accept: application/json;odata=minimalmetadata` and send `DataServiceVersion`
and `MaxDataServiceVersion: 3.0;NetFx`; a table's name is checked (a letter, then 2 to 62 letters
or digits) before its entities are asked for, and sent as written. The Table service's error
body `{"odata.error": {"code", "message": {"value"}}}` is read like the others.

Bounds: one deadline per request (10 minutes by default) from the connection to the last byte; a
listing page at most 16 MiB and 10 000 pages; a marker or continuation repeated is an error; a
listing stops at the evaluator's row cap; a file's bytes at the evaluator's byte cap, refused at
once when `Content-Length` announces more. No proxy and no redirect. The XML is read without a DTD
and with a node cap.

Errors: HTTP 401 and 403 are credential errors (the service's code, such as
`AuthenticationFailed`, is shown); 400, 404, 409, 412 and 416 are catchable `DataSource.Error`s
("Azure Storage: `raw/none.csv` answered HTTP 404: BlobNotFound: …"); other statuses and answers
that do not read are fatal.

## Credentials and sign-in

| Kind | How |
|---|---|
| Account key | `source.credentials {kind: "azurestorage", account, key}`: each request signed with Shared Key: the verb, eleven empty standard header lines (`Content-Length` empty for a GET), the `x-ms-` headers in lower case and sorted, then `/<account><encoded path>` and the query parameters in lower case, sorted, one per line; HMAC-SHA256 under the decoded key, in base64, sent as `Authorization: SharedKey <account>:<signature>`. In path style the account appears twice in the resource, as Learn says for the emulator. |
| Organizational account | `source.sign_in {kind: "azurestorage", account}` (scope `https://storage.azure.com/.default`, renewed; [sign-in.md](../dev/sign-in.md)), or a token entered with `source.credentials {kind: "azurestorage", account, authentication: "token", token}` (used as given, not renewed): `Authorization: Bearer` |
| Shared access signature | `source.credentials {…, authentication: "sas", token}`: the token as the portal gives it (`sv=…&sig=…`, a leading `?` dropped; `name=value` pairs, one a non-empty `sig`, at most 64, visible ASCII, no `#`, not a URL), appended as given to each request's query string after the request's own parameters, with no `Authorization` header. It is sent only over HTTPS, or to a loopback address (the emulator, the tests' fake): a plain-HTTP address elsewhere is refused before any request. A parameter the request sets itself (`comp`, `marker`…) is refused. Error messages mask the token's values. |
| Anonymous | `source.credentials {…, authentication: "anonymous"}`: no authorization (public containers) |

Credentials are kept in memory for the session, keyed by the account's name (`host:port/account`
in path style), so a key entered for `contoso` serves `https://contoso.blob.core.windows.net` and
`https://contoso.dfs.core.windows.net/raw`. Without one, the connector uses the account's
sign-in, else `BICRAFT_AZURE_STORAGE_KEY` (an account key), else `BICRAFT_AZURE_STORAGE_TOKEN`.
`BICRAFT_AZURE_STORAGE_ENCRYPT=0` allows `http://` URLs (an emulator);
`BICRAFT_AZURE_STORAGE_CA_FILE` and `_TRUST_SERVER_CERTIFICATE` set the TLS trust. Keys and tokens
appear in no answer, log or error. Privacy levels are keyed by the same account name, whether the
query names the account or a URL of it; a path-style key (`127.0.0.1:10000/devacct`) reads back
as its account, so Data source settings can pass it to `source.credentials`.

The Table service signs a shorter string with the same key (Learn, *Authorize with Shared Key*,
the Table service's format, the same for all its versions): `GET`, empty `Content-MD5` and
`Content-Type` lines, the date line (the `x-ms-date` value: it is never empty here, unlike the
Blob service's), then `/<account><encoded path>` with only a `comp` parameter appended
(`?comp=…`), no `x-ms-` headers. Learn gives no worked example of it with a key; the layout is
checked against the page, the HMAC against RFC 4231, and the fake recomputes the signature from
the request it received.

Which kinds each connector takes (Learn's connector pages): Blob Storage and Data Lake Storage
Gen2 every kind above; **Azure Table Storage** the account key and an organizational account (a
token; the page lists *Account key* and its limitations speak of Microsoft Entra
authentication): a shared access signature is refused with that reason, and anonymous access
because the Table service has none; **Azure HDInsight (HDFS)** the account key and anonymous
access: a token or a shared access signature is refused with that reason. The refusal comes
before any request.

`source.navigate {kind: "azurestorage", account}` lists the containers, each item (kind `Folder`)
`AzureStorage.Blobs(account){[Name=…]}[Data]` then a `#"Removed Other Columns"` step that keeps the
columns that load (`Content` and `Attributes` do not), as a local folder's file list. With
`container`, the container's files are listed as a folder's are (`navigate::file_list`, shared with
`Folder.Files` and `SharePoint.Files`): its file list (`Folder`) and, when it holds a CSV file,
its CSV files appended (`Combined`, read as the first one is), both over
`AzureStorage.Blobs(account){[Name=container]}[Data]`. `{kind: "azurestorage", url}` lists a Data
Lake folder the same way over `AzureStorage.DataLake(url)`. `delimiter` and `detect_types` apply to
the combined item as for a folder.

`{kind: azurestorage, account, service: table}` lists the account's tables (kind `Table`), each
`AzureStorage.Tables(account){[Name=…]}[Data]`; `service: hdinsight` writes the containers' and a
container's items over `HdInsight.Containers(account)` and `HdInsight.Files(account, container)`.

## Get data

Get data has four entries, *Azure Blob Storage*, *Azure Data Lake Storage Gen2*, *Azure Table
Storage* and *Azure HDInsight (HDFS)* (EN, FR). Table Storage takes the account's name or URL
and offers the account key or an organizational account; HDInsight (HDFS) the storage account and
an optional container, with the account key or anonymous access. Blob
Storage takes the account's name or URL and an optional container (empty: the containers; a name:
that container's file list and CSV files appended); Data Lake Storage Gen2 the folder's URL. Both
take an authentication (account key, organizational account, shared access signature, anonymous)
and its secret, a password field: Connect runs `source.credentials {kind: azurestorage, account,
authentication, key | token}` when a secret is typed or anonymous is chosen (the field is emptied
at once, the secret kept out of the app's command history), then `source.navigate`. An empty
secret uses what the session already holds for the account: an organizational account's sign-in
runs from the command palette (`source.sign_in {kind: azurestorage, account}`). Previews and Load
pass the answer's `allow_connectors` (`azurestorage`); Transform data opens the items in the Power
Query editor.

## Data source settings

An Azure Storage account is listed (as *Azure Storage*) when a query names it or a credential is
held for it; its credential shows as *Account key*, *Organizational account*, *Shared access
signature (SAS)* or *Anonymous*. Edit Permissions opens on the kind held, never showing its
secret; picking another kind and typing its secret, or choosing anonymous access, runs
`source.credentials {kind: azurestorage, account, authentication, key | token}` on OK (the field
emptied, the secret out of the history); an empty secret changes nothing. Sign in… and Sign out
run `source.sign_in` and `source.sign_out {kind: azurestorage, account}`; Clear Permissions
`source.credentials {…, clear: true}`.

## Tested

Against the fake server only (`crates/azstorage/tests/fake_storage.rs`,
`crates/engine/tests/model/azstorage_tests.rs`): a Shared Key signature the fake recomputes with
its own canonicalization, a bearer token, anonymous access, a wrong key refused; containers, blobs
and Data Lake paths over several pages; a CSV blob combined into a table with `Csv.Document`,
loaded and refreshed; a Data Lake folder flat and as a tree; missing blobs and filesystems
catchable; a listing that never ends, a repeated marker, a body that is not XML and an announced
length of 1 TiB stopped. The string to sign is checked against Learn's layout, the HMAC against
RFC 4231. A shared access signature appended to every request (the fake checks each of its
parameters and the absence of an `Authorization` header), a wrong one refused without showing it,
and plain HTTP to a remote host refused before any request. Get data's two entries
(`crates/ui/src/tests/get_data_storage_ui_tests.rs`): a container's CSV files combined, previewed
and loaded with the account key, the containers with a token, a Data Lake folder anonymously and
with a shared access signature. The readers are fuzzed (`azstorage_answers`,
[checks.md](../dev/checks.md#fuzzing)).

Table Storage and HDInsight (2026-12-15), against the fake only: the Table service's string to
sign (Learn's layout, the fake's own canonicalization), tables and entities over several pages
with `NextTableName`, `NextPartitionKey` and `NextRowKey`, Learn's example entity typed, a token
accepted, a wrong key, a shared access signature and anonymous access refused, a listing that
never ends, a repeated continuation, a body that is not JSON and the row cap stopped; a table
loaded once its `Content` is expanded (`crates/engine/tests/model/azstorage_tests.rs`); Get
data's two new entries and Data source settings changing an account key to a shared access
signature (`crates/ui/src/tests/get_data_storage_ui_tests.rs`); Data Lake's `creationTime` read
from the fake's Windows file times.

## OneLake Files

**Sources.** Microsoft Learn: the connector page *OneLake Files* (Preview; source kind
`OneLakeFile`, Microsoft Entra ID only; function `OneLake.Contents` with a required text `path`,
sample `/workspaceId/artifactId/partial/path`, and an optional record, sample `[ConnectionTimeout =
0]`; it shows no Navigator or table shape), *OneLake access with APIs* (OneLake answers the ADLS
Gen2 and Blob APIs at `https://onelake.dfs.fabric.microsoft.com`; the account is always
`onelake`, the filesystem the workspace, paths `/<workspace>/<item>.<itemtype>/<path>` by names,
the item type required, or `/<workspaceGUID>/<itemGUID>/<path>` by ids; tokens of the Storage
audience only) and *OneLake and Azure Data Lake Storage API parity* (a workspace-level
`resource=filesystem` listing is valid).

`OneLake.Contents(path [, options])` runs on this connector (`allow_connectors:
["azurestorage"]`): the path's first segment is the filesystem, the rest the listing's
`directory`, so it reads as `AzureStorage.DataLake` does a URL
`https://onelake.dfs.fabric.microsoft.com/<path>`. The table is the files under the path,
recursively, in `AzureStorage.DataLake`'s flat shape (above); Learn shows none, so this shape is
BIcraft's own, not compared with Desktop. The path is checked before any request: it starts with
`/`, names a workspace and an item, the item an id (a GUID) or a name with its type
(`Orders.Lakehouse`); a URL, `.` or `..`, a backslash, a control character, more than 4096 bytes
or 256 segments is refused. `ConnectionTimeout` (a duration, or seconds from 1 to 86400; 0 keeps
the connector's bound) sets the connection timeout; other options are refused by name.

OneLake takes a Microsoft Entra token only: the credential is the Azure Storage one of the
account `onelake` (`source.sign_in {kind: azurestorage, account: onelake}`, whose scope
`https://storage.azure.com/.default` is the Storage audience, or `source.credentials {kind:
azurestorage, account: onelake, authentication: token, token}`, else
`BICRAFT_AZURE_STORAGE_TOKEN`); an account key, a shared access signature or anonymous access is
refused before any request. No error shows the token, even one the service writes back. Privacy
levels and Data source settings name the source `onelake.dfs.fabric.microsoft.com`, an Azure
Storage source normalized as the account `onelake`, so they meet the credential. `source.navigate
{kind: onelake, path, delimiter?, detect_types?}` lists the folder's files as a folder's (its file
list and its CSV files appended) over `OneLake.Contents(path)`.

Tested against the fake server only, addressed as a path-style `onelake` account
(`crates/azstorage/tests/fake_storage.rs`, `crates/engine/tests/model/azstorage_tests.rs`): a
folder listed, a file's `Content` read, a CSV file combined, previewed and loaded; key, SAS and
anonymous credentials refused; paths outside the shape and unknown options refused before any
request; a token echoed by the server masked. Not done: a real OneLake (never reached); a path
that names a file (only folders are listed); shortcuts' special cases. Get data's *OneLake Files*
entry (2026-12-16) takes the path and an optional access token, stored as the account `onelake`'s
(`source.credentials {kind: azurestorage, account: onelake, authentication: token}`) before
`source.navigate {kind: onelake, path}`.

## Not done

- A real storage account: the bearer token, Data Lake folders (Azurite serves none) and OneLake are untried.
- Service principals (Learn lists them); Table Storage's Shared Key Lite, `$filter`/`$select`
  folding and Atom answers (JSON only).
- A shared access signature in an environment variable, and a SAS URL pasted whole (the token is
  typed alone).
- Get data's Blob entry lists one container at a time as a folder (no combine across
  containers).
- The Common Data Model folder view, `HierarchicalNavigation` compared with Desktop; the columns,
  the containers and tables tables, the entities' `Content` record and the Navigator's M not
  compared with Desktop; Data Lake's `creationTime` format from the SDK, not from the service.
