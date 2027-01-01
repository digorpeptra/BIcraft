# Workbooks that are not `.xlsx`

`Excel.Workbook` and Get data read, beside `.xlsx` and `.xlsm` ([data-sources.md](data-sources.md#library)):

| File | Reader (`crates/data/src/m/workbooks/`) | Written from |
|---|---|---|
| `.xlsb`, Excel's binary workbook | `xlsb.rs` | [MS-XLSB](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-xlsb/) |
| `.xls` of Excel 97 to 2003 (records of version 8) | `xls.rs`, `cfb.rs` | [MS-XLS](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-xls/), [MS-CFB](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-cfb/) |
| `.xls` of Excel 5 and 95 (version 5) | `xls.rs` | [MS-XLS] for what both versions share; what differs (below) by files of ours that LibreOffice 24.2 reads as they were meant |
| `.ods`, OpenDocument | `ods.rs` | OASIS OpenDocument 1.2, and files LibreOffice 24.2 wrote |

Sources: the public specifications above and black-box use of LibreOffice 24.2 as a program (files it wrote,
files of ours it read); no code of another reader was read.

Each reader gives sheets, shared strings, number formats, tables, names and a walk over the cells that hold a
value; `lib/source.rs` makes the same values of them as of an `.xlsx`, so everything
[data-sources.md](data-sources.md#library) says of `Excel.Workbook` holds: items and their order, dates by number format, the
day added to serials before 1 March 1900, errors, blanks, first rows only for a preview, the fast path. A sheet's
cells are read as far as they are asked for. The whole file is read into memory (a worksheet of an `.xlsx` is
not).

## `.xlsb`

- The package of an `.xlsx` with parts of records: a kind of 1 or 2 bytes, a length of 1 to 4 (7 bits each), the data.
- Read: `BrtWbProp` (date system), `BrtBundleSh`, `BrtName`, `BrtExternSheet` and the supporting links it counts
  (add-ins included); `BrtSSTItem`; `BrtFmt` and the `BrtXF` of the cells' own list; `BrtRowHdr`, the cell records and the
  formulas' kept values; `BrtBeginList` and `BrtBeginListCol`.
- A part is one sheet's: a second sheet that names it is left out.

## `.xls`

- The stream `Workbook`, else `Book`, at the root of the compound file; a workbook embedded in another has a stream
  of the same name in a storage of its own. Bare records without a compound file are read too.
- Texts go on in `Continue` records, whose first byte says again whether characters have one or two bytes; the runs
  of a rich text and its phonetic text go on without that byte.
- A formula's text is in the `String` record after it. A chart on a sheet has records of its own between `BOF` and
  `EOF`, numbers among them, which are no cells. A chart sheet is listed, empty; a Visual Basic module is not.
- Tables are `Feature11` and `Feature12`; the name shown is in `List12`.
- A name's rows 1 to 65,536 are whole columns, its columns A to IV whole rows.
- **Version 5** differs so: texts are in the code page of `CodePage` (10000 and 32768 are Mac OS Roman, 32769 is
  Windows-1252, one that is not known is read as Windows-1252), with no byte for their width, in `Label` and `RString`
  records and not in a shared table; a number format's length has one byte; a name's
  reference holds its sheets itself, rows in 14 bits and columns in a byte.
- A sheet's records end where the next sheet's start, so a file cannot have one place read for many sheets.

## `.ods`

- The tables of `content.xml`. `table:number-rows-repeated` and `table:number-columns-repeated` are followed only for
  cells that hold a value; those may take as many bytes as a workbook's parts may, past which the file is
  refused (`LimitExceeded`).
- Values come from `office:value`, `date-value`, `time-value`, `boolean-value` and `string-value`, else from the cell's own
  paragraphs, a line each; not from its comment, drawings, nested tables or ruby texts. An error is a
  text that LibreOffice marks (`calcext:value-type="error"`); its own ones (`Err:502`) are read as the one it writes
  to an `.xlsx`: `#N/A` for `Err:523`, else `#VALUE!` (502, 509 and 522 tried).
- Blanks and line breaks in a paragraph are kept as they are. OpenDocument reads several as one blank, but LibreOffice
  writes and reads a cell's as they are.
- A date is the one written. LibreOffice counts serials from 1899-12-30, so an Excel date before 1 March 1900
  that went through it is one day earlier than in the `.xlsx`. A time or duration is counted from the
  document's `table:null-date`, as in an `.xlsx` of that date system.
- `table:database-range` is a table (`table:contains-header="false"`: no header row, columns named `Column1`…), except the
  range of a sheet's own filter. Named ranges of the document and of a sheet are defined names; print ranges are
  attributes here, and are not listed. A sheet kept of another file (`table:table-source`) is left out.

## Refused by name

An `.xls` encrypted with the password Excel uses when only the structure is protected (`VelvetSweatshop`, [MS-XLS] 2.2.10 and
2.4.117) opens (2026-12-31, `workbooks/pass.rs`): RC4 of 40 bits and through the system's library ([MS-OFFCRYPTO] 2.3.5, 2.3.6). The older
way, by exclusive or, is refused. Checked on files our script encrypted, which `msoffcrypto-tool` and `xlrd` read too.

A workbook protected by a password (`EncryptedPackage`, `FilePass`, `encryption-data` in the manifest); one of Excel 4
or older; an OpenDocument file that is no spreadsheet. A file cut short, or whose chains of sectors do not end, is
"not a valid Excel workbook" with what is wrong; no part of it is loaded.

## What was compared

- `tests_workbook_files.rs`: random workbooks written by `testsupport/workbook_files.rs` in every format; each file read
  item by item and cell by cell as the `.xlsx` of the same workbook.
- `cargo run -p bicraft-data --all-features --example workbook_compare FIRST OTHER…` compares any files so. On
  2026-12-24, with LibreOffice 24.2.7: twelve random `.xlsx` it saved as `.xls` read as those it saved as `.xlsx`
  (3,568 cells, none differs), as `.ods` too once line breaks were kept; our `.xls` of both versions and our `.xlsb` read
  by LibreOffice hold the cells they were written with, a `.xls` of `xlwt` 1.3 too.
- `crates/data/tests/workbooks/`: two workbooks LibreOffice saved as `.xlsx`, `.xls` and `.ods` (both date systems, merged
  cells, a hidden and an empty sheet, formulas' errors), read the same in the gate. Ten larger ones on 2026-12-24: 1,547 cells
  each in the `.xls`, none differs; in the `.ods` LibreOffice's own errors alone did, corrected since.
- Not checked with another program: tables in `.xls` (LibreOffice drops them) and the references of names in `.xlsb`
  (LibreOffice reads the names, not what they refer to).
