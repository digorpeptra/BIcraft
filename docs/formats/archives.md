# ZIP archives in Get data

Written from PKWARE's public description of the format
([APPNOTE](https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT), 4.3.7, 4.3.12, 4.3.14 to 4.3.16, 4.4.1.4, 4.4.4, 4.5.3) and from the
reference pages of the M functions named below. Code: `crates/data/src/m/navigate/archive.rs`.

Power Query has no function that opens an archive. The query Get data writes reads the archive itself, with
functions Microsoft Learn documents, so nothing in it is particular to BIcraft:

| Step | What it is |
|---|---|
| `Archive` | `Binary.Buffer(File.Contents(path))` |
| `Files` | the files as records of `Name`, `Content` and `Next`: the end record is the last `PK 05 06` of the file's last 65,557 bytes, and gives the number of files and where their list starts (or the Zip64 record does, when these do not fit); each entry gives the name, the method, the packed size and where the file is. `Content` is `Binary.Range`, unpacked by `Binary.Decompress(…, Compression.Deflate)` unless stored, and only when it is used |
| `Extracted File` | the file by its name: `List.Single(List.Select(Files, each [Name] = "…"))[Content]` |
| the rest | what the Navigator writes for a file of that kind, over `Extracted File` |

- A file is found by its name at each refresh, so an archive written again with other files, or the same ones
  longer, is read as it is then. Sizes come from the list, never from a file's own header, where a program
  that does not know them beforehand leaves zeros.
- A name is UTF-8 when bit 11 of its flags says so, else code page 437, as the format says.
- **Items.** Those of each file (text, JSON, XML, workbooks, Parquet, PDF, Access; `.gz` in an archive too), in the
  archive's order, under the file's name when the archive holds several (`book Sheet1`), with its folder and
  extension when two files would have one name. Then, kind `Combined`, the `.csv` files appended, when there are two or
  more and all have the same headers. Folders and what macOS adds (`__MACOSX/`) are not listed.
- **Listed with why they do not load:** a file protected by a password; one whose size or CRC-32 is not the list's;
  a method other than stored and deflate; two files of one name; a SQLite or DuckDB database, which a driver reads
  from a file of its own; an archive in the archive; an extension no kind reads.
- **Zip64** (more than 65,534 files, or 4 GiB): a value that does not fit is in the 8-byte fields of the Zip64 record or
  of the entry's extra field, in the order of the format. Every query reads them, so an archive that grows into
  one is still read.
- **Refused:** an archive in several files, a list that is missing or damaged, files that share bytes (how a
  small archive swells to a huge one).
- **Limits.** Listing reads each file to its end, a block at a time, to check its size and CRC-32, never past the size
  its list gives, and stops at four times `max_bytes` (256 MiB, less under a memory limit) in all: a text file
  after that is listed on its start, as one outside an archive is, any other says so. A list of files over 64 MiB is refused.
- **Names** only find a file: nothing is written where one says, whatever folders it climbs out of.
- **A list that is damaged** is an error of the query too, which stops at the first entry that is not one.

## Large archives

A local archive is never held whole. `Binary.Buffer` of a file past `max_bytes` leaves its bytes there, and `Binary.Length`
of it asks for the file's size (without `Binary.Buffer`, such a file is refused as before);
`Binary.Range` of it reads a part of up to 128 KiB at once and a longer one when it is used; `Binary.Decompress` of such a
part unpacks it as it is read. So:

- A text file loads by blocks ([Fast CSV loading](data-sources.md#fast-csv-loading)), typed on every core, as does each of
  the text files appended when their columns are the same. The fast path takes any expression that gives such a part and calls only
  `File.Contents`, `Folder.Files` and the functions of binaries, lists, numbers and texts
  (`Steps::only_takes_apart` in `crates/data/src/m/fastcsv.rs`), not one wording of the query.
- It may take more than `max_bytes`, up to 200 times its packed size and `max_file_bytes` (64 GiB). A file past that is one
  made to swell (deflate packs at most 1,032 to 1): the evaluator reads it, and stops at `max_bytes`.
- A file of another kind is unpacked whole, so it is held to `max_bytes`; the archive around it is not.

## Behind a URL and in a folder

- **URL** (`source.navigate {kind: web}`): an address whose name ends in `.zip`, or that gives an archive which is not an
  Office or OpenDocument document, lists as a file does, `Archive` being `Binary.Buffer(Web.Contents(url))`. It is asked for once:
  the items are found in a copy in a temporary folder, removed after. An archive a service sends is held whole, within `max_bytes`.
- **A folder's archives in one table** (2026-12-31): in a local folder of 2 to 1,000 `.zip` files whose CSV files all have the same headers,
  an item appends them (`… archives (combined)`). The query lists the folder at each refresh, so an archive put there later comes with it.
- **Folder** (local, SharePoint, Hadoop, Azure Storage): after the folder's own items, those of its `.zip` files, named after
  the archive (`sales jan`); `Archive` is `Binary.Buffer(<the file list>{[#"Folder Path"=…, Name=…]}[Content])`. The first 20 archives are opened, and
  no more once those a service sent pass `max_bytes`; the others are listed with that reason.

## Files compressed alone

`Compression.Type` on Microsoft Learn lists none, GZip, Deflate, Snappy, Brotli, LZ4 and Zstandard, and the page of
`Binary.Decompress` names GZip and Deflate only (both read on 2026-12-24). So `.gz` is read, from a file, in an archive and
behind a URL; `.bz2` has no function in Power Query, and is refused with the advice to extract it.

Not compared with Power BI Desktop: that it runs the query as BIcraft does. The query does not check the CRC-32;
the Navigator does.
