# Hadoop File System (HDFS) connector (as implemented)

Status: implemented 2026-12-14 (G21, G58). `Hdfs.Files` and `Hdfs.Contents` in BIcraft's Power
Query evaluator over the WebHDFS REST API of a Hadoop name node (`crates/webdata/src/hdfs.rs`),
opt-in like the other connectors: they run only for `allow_connectors: ["hdfs"]`. Get data's
*Hadoop File (HDFS)* entry lists a folder through `source.navigate {kind: hdfs, url}`.

**Sources.** Public documentation only: the Power Query M reference on Microsoft Learn
(*Hdfs.Files*: `Hdfs.Files(url as text) as table`, a row per file found at the folder URL and its
subfolders, with its properties and a link to its content; *Hdfs.Contents*: `Hdfs.Contents(url as
text) as table`, a row per folder and file found at the folder URL), and Apache Hadoop's *WebHDFS
REST API* page (Hadoop 3.3.5: the `http://<host>:<port>/webhdfs/v1/<path>?op=…` URLs,
`LISTSTATUS` and its `FileStatuses` answer, `OPEN` and its temporary redirect to a data node, the
`user.name` and `delegation` parameters, the `RemoteException` error body and its status codes).
Microsoft Learn's connector page for HDFS was not found (404 on 2026-12-14), so the Get data
entry's name, its authentication kinds and the URL forms Desktop accepts are not documented
there. The tests run against an in-process name node of our own (`crates/webdata/src/fake.rs`,
`start_hdfs`) and, since 2027-01-01, a real Hadoop 3.3.6 in a container (`oracles/real-servers/hdfs.sh`): folders and files with spaces, accents, `+`, `#` and `%` in
their names. That found one fault, corrected: a name's own `%` was sent as it is, so `100%.csv` was refused and `100%41.csv` would have been read as `100A.csv`. No Desktop capture was used.

## Functions

| Function | Answer |
|---|---|
| `Hdfs.Files(url)` | One row per file under the folder, subfolders followed depth first (a folder's files before its subfolders'), columns `Content` (binary), `Name`, `Extension` (lower case, with its dot), `Date accessed`, `Date modified`, `Date created`, `Attributes` (`Kind` `"File"`, `Size`, `Directory` false) and `Folder Path` (the folder's URL as written, ending with `/`): the columns of `Folder.Files` and `SharePoint.Files`, so `Content` combines the same way (`Csv.Document`, `Excel.Workbook`, `Parquet.Document`) |
| `Hdfs.Contents(url)` | The folders, then the files, directly in the folder, same columns; a folder's `Content` is its own `Hdfs.Contents` table, read when used |

The URL is the name node's `http` or `https` address followed by the folder's path
(`http://host:9870/data/sales`); a path that starts with `/webhdfs/v1` is read as the REST path.
`hdfs://`, `webhdfs://` and `swebhdfs://` URLs are refused with the form to use, as are a query
string, a fragment and `.` or `..` segments. A file's URL is refused (`LISTSTATUS` answers a
file with one entry with an empty `pathSuffix`).

| Value | From `FileStatus` |
|---|---|
| `Name` | `pathSuffix` (an entry whose name holds `/`, or is `.` or `..`, refuses the listing) |
| `Date modified`, `Date accessed` | `modificationTime`, `accessTime`: milliseconds since 1970-01-01, as UTC datetimes; 0 (no access time kept) is null |
| `Date created` | null: HDFS keeps no creation time |
| `Attributes[Size]` | `length` for a file, null for a folder |
| kind | `type` `FILE` or `DIRECTORY`; `SYMLINK` and other kinds are left out |

## Requests

- A folder is listed with one `GET …/webhdfs/v1/<path>?op=LISTSTATUS` (the path percent-encoded),
  `Accept: application/json`. `Hdfs.Files` lists at most `Settings::max_pages` (10 000) folders
  and follows folders at most 64 deep; each answer is read up to the client's size cap (256 MB).
  `LISTSTATUS_BATCH` paging is not used.
- A file is read only when its `Content` is used: `GET …?op=OPEN`, then the data node the name
  node's redirect (`307` and `Location`) names. A redirect is followed on the same scheme only
  (an `http` name node never sends the read to `https` or another scheme, nor the reverse), at
  most `Settings::max_redirects` (10) times; the body is read up to the evaluation's byte cap.
- Credentials: anonymous by default (a cluster without security then takes the request as its
  default web user, as the WebHDFS page says); the credential `source.credentials {kind: web}`
  stores for the URL is sent when there is one (basic or bearer, as for `Web.Contents`), each
  hop looked up for its own URL. Kerberos (SPNEGO), delegation tokens and `user.name` are not
  sent. Privacy levels and Data source settings name the URL as a web source.
- Errors: a `401`, `403` or `407` is a credentials error saying that BIcraft signs in without
  Kerberos only; any other status a data source error with the `RemoteException`'s exception and
  message (`FileNotFoundException: File /x does not exist.`).

## Get data

`source.navigate {kind: hdfs, url}` lists the folder as a local folder's Navigator does
([data-sources.md](data-sources.md), *Navigator*): the file list, `Hdfs.Files(url)` then
`Table.SelectColumns` of its loadable columns, and `<folder> (combined)` when it holds CSV files.
Get data's *Hadoop File (HDFS)* entry (EN, FR) takes the folder URL and a credential (anonymous by
default) like the Web entries; previews and Load pass `allow_connectors: ["hdfs"]`. The entry's
name and its Navigator are BIcraft's; Desktop's own HDFS entry and Navigator were not observed.
