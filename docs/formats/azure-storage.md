# Azure Blob Storage and Azure Data Lake Storage Gen2 connector (`crates/azstorage`)

Status: implemented 2026-12-14 (G21); Get data's entries and shared access signatures
2026-12-14. **It has not been tried against a real storage account.**
No account was available, so the Storage REST API is implemented from the sources below and
tested only against the scripted HTTP server of `crates/azstorage/src/fake.rs`.

It runs these functions in BIcraft's Power Query evaluator:

- `AzureStorage.Blobs(account [, options])`, the Azure Blob Storage connector;
- `AzureStorage.DataLake(endpoint [, options])`, the Azure Data Lake Storage Gen2 connector;
- `AzureStorage.BlobContents(url [, options])` and `AzureStorage.DataLakeContents(url [, options])`.

The connector reads over HTTPS unless the caller turns encryption off, and authorizes each
request with the account key (Shared Key), a Microsoft Entra access token, a shared access
signature (SAS), or nothing (anonymous). It is opt-in like the other connectors ([data-sources.md](data-sources.md),
*Connectors*): it runs only for `allow_connectors: ["azurestorage"]` (CLI `--allow-connector
azurestorage`). `AzureStorage.Tables` (Azure Table Storage) is still named and refused.

**Sources.** Microsoft Learn: the Power Query M function reference pages of the five
`AzureStorage.*` functions (signatures, the options `BlockSize`, `RequestSize`,
`ConcurrentRequests`, `HierarchicalNavigation`); the connector pages *Azure Blob Storage*, *Azure
Data Lake Storage Gen2* and *Azure Table Storage* (authentication kinds, the account and URL
forms, limitations; *Shared access signature (SAS)* among Blob Storage's and Data Lake Storage
Gen2's authentication kinds, *Account key* only for Table Storage); *Grant limited access to data
with shared access signatures* and *Create a service SAS* (the token appended to the resource's
URI, `?` not part of it; `spr`); the Storage REST API pages *List Containers*, *List Blobs*, *Get Blob*,
*Path - List*, *Authorize with Shared Key*, *Authorize with Microsoft Entra ID*, *Versioning for
Azure Storage* and *Status and error codes*. No Power BI Desktop observation: the tables'
columns and the Navigator's M are not compared with Desktop.

## The functions

| Function | Returns |
|---|---|
| `AzureStorage.Blobs(account)` | The account's containers: `Name`, `Data` (the container's blobs, listed when used) |
| a container's `Data` | One row per blob: `Content` (binary, read when used), `Name` (the blob's whole name, `2026/eu/sales.csv`: blob storage has no folders), `Extension` (lower case, with its dot), `Date accessed` (null), `Date modified` (`Last-Modified`), `Date created` (`Creation-Time`), `Attributes` (`Content Type`, `Kind`, `Size`, `Directory`), `Folder Path` (the container's URL with a trailing `/`) |
| `AzureStorage.DataLake(url)` | The files under the URL's folder, recursively: the same columns, `Name` the file's name and `Folder Path` its folder's URL with a trailing `/`; `Date created` null (Path - List does not document it) |
| `AzureStorage.DataLake(url, [HierarchicalNavigation = true])` | One folder level, folders first: a folder's `Content` is the next level's table (`Kind` `Folder`, `Directory` true), a file's its bytes |
| `AzureStorage.BlobContents(url)`, `AzureStorage.DataLakeContents(url)` | The bytes of the blob or file at the URL |

The account argument is a name (`contoso`: `https://contoso.blob.core.windows.net`, or
`.dfs.` for Data Lake) or a URL. `AzureStorage.Blobs` takes the account only (Learn: container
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

Every request carries `x-ms-date` and `x-ms-version: 2021-12-02` (a version that lists
`Creation-Time` and accepts bearer tokens). Paths are percent-encoded segment by segment.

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
| Organizational account | `source.sign_in {kind: "azurestorage", account}` (scope `https://storage.azure.com/.default`, renewed; [sign-in.md](../sign-in.md)), or a token entered with `source.credentials {kind: "azurestorage", account, authentication: "token", token}` (used as given, not renewed): `Authorization: Bearer` |
| Shared access signature | `source.credentials {…, authentication: "sas", token}`: the token as the portal gives it (`sv=…&sig=…`, a leading `?` dropped; `name=value` pairs, one a non-empty `sig`, at most 64, visible ASCII, no `#`, not a URL), appended as given to each request's query string after the request's own parameters, with no `Authorization` header. It is sent only over HTTPS, or to a loopback address (the emulator, the tests' fake): a plain-HTTP address elsewhere is refused before any request. A parameter the request sets itself (`comp`, `marker`…) is refused. Error messages mask the token's values. |
| Anonymous | `source.credentials {…, authentication: "anonymous"}`: no authorization (public containers) |

Credentials are kept in memory for the session, keyed by the account's name (`host:port/account`
in path style), so a key entered for `contoso` serves `https://contoso.blob.core.windows.net` and
`https://contoso.dfs.core.windows.net/raw`. Without one, the connector uses the account's
sign-in, else `BICRAFT_AZURE_STORAGE_KEY` (an account key), else `BICRAFT_AZURE_STORAGE_TOKEN`.
`BICRAFT_AZURE_STORAGE_ENCRYPT=0` allows `http://` URLs (an emulator);
`BICRAFT_AZURE_STORAGE_CA_FILE` and `_TRUST_SERVER_CERTIFICATE` set the TLS trust. Keys and tokens
appear in no answer, log or error. Privacy levels are keyed by the same account name, whether the
query names the account or a URL of it.

`source.navigate {kind: "azurestorage", account}` lists the containers, each item (kind `Folder`)
`AzureStorage.Blobs(account){[Name=…]}[Data]` then a `#"Removed Other Columns"` step that keeps the
columns that load (`Content` and `Attributes` do not), as a local folder's file list. With
`container`, the container's files are listed as a folder's are (`navigate::file_list`, shared with
`Folder.Files` and `SharePoint.Files`): its file list (`Folder`) and, when it holds a CSV file,
its CSV files appended (`Combined`, read as the first one is), both over
`AzureStorage.Blobs(account){[Name=container]}[Data]`. `{kind: "azurestorage", url}` lists a Data
Lake folder the same way over `AzureStorage.DataLake(url)`. `delimiter` and `detect_types` apply to
the combined item as for a folder.

## Get data

Get data has two entries, *Azure Blob Storage* and *Azure Data Lake Storage Gen2* (EN, FR). Blob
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
[fuzzing.md](../fuzzing.md)).

## Not done

- A real storage account: the Shared Key signature, the bearer token and the listings as the
  service writes them are untried.
- Service principals (Learn lists them); Azure Table Storage (`AzureStorage.Tables`).
- A shared access signature in an environment variable, and a SAS URL pasted whole (the token is
  typed alone).
- The Data source settings dialog's fields for an account key or a SAS, and its Sign in… for an
  account (the palette's `source.sign_in` runs it); Get data's Blob entry lists one container at a
  time as a folder (no combine across containers).
- `Date created` of Data Lake files, the Common Data Model folder view, `HierarchicalNavigation`
  compared with Desktop; the columns, the containers table and the Navigator's M not compared with
  Desktop.
