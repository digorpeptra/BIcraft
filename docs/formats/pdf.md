# PDF files (`Pdf.Tables`, `crates/data/src/pdf/`)

Status (G108, 2026-12-12): `Pdf.Tables` gives each page of an unencrypted PDF file as a row of a
navigation table, the page's text in rows and columns, then the tables found inside pages
(`Kind` "Table": ruled grids and aligned text, joined across pages). Nothing here was compared
with Desktop: the reader is tested on files BIcraft's tests write and on mutated copies of them
(the `pdf_read` fuzz smoke test).

**Sources.** ISO 32000-1:2008 (*Document management — Portable document format — Part 1:
PDF 1.7*, as Adobe published it): §7.2–§7.5 (syntax, objects, filters, file structure,
cross-reference streams, object streams), §7.7.3 (page tree), §8.3–§8.4 (coordinate systems,
graphics state), §8.5 (path construction and painting), §8.8–§8.10 (images, form XObjects), §9.2–§9.10 (text state and operators,
simple and composite fonts, CMaps, `ToUnicode`), Annex D (the Latin character set and its codes
in the standard encodings); Adobe's public glyph naming conventions (the `uniXXXX`/`uXXXX`
forms, suffixes, ligature components); the Microsoft Learn page of `Pdf.Tables` (its syntax,
its options and their defaults, and the `Name`, `Kind`, `Data` columns of its example). No PDF library's code was read;
no crate is used beyond `miniz_oxide` (already a dependency) for `FlateDecode`.

## What is read

- **File structure.** The `%PDF-` header, cross-reference tables and cross-reference streams
  (with their PNG predictors), the `/Prev` chain, hybrid files' `/XRefStm`, object streams. A
  file whose cross-reference does not read, or does not lead to the catalog, is rebuilt from its
  `n g obj` headers (a later definition wins) and its last `trailer` (else an xref stream's
  dictionary, else the first `/Type /Catalog`).
- **Filters.** `FlateDecode` (zlib, or raw deflate when the header is missing; a wrong checksum
  alone is accepted), its PNG predictors 10–15, `ASCIIHexDecode`, `ASCII85Decode`,
  `RunLengthDecode`.
- **Pages.** The page tree in order, with inherited `Resources`; `StartPage` and `EndPage`
  (whole numbers from 1) select pages. `Contents` as one stream or an array of streams.
- **Text.** The graphics state (`q`, `Q`, `cm`), the text state (`Tc`, `Tw`, `Tz`, `TL`, `Ts`,
  `Tf`), positioning (`Td`, `TD`, `Tm`, `T*`), showing (`Tj`, `TJ` with its adjustments, `'`,
  `"`), form XObjects (`Do`, with their `Matrix` and `Resources`, 12 levels at most). Every
  glyph is placed in user space from its font's width. Invisible text (`Tr 3`, as on pages with
  a recognised text layer) is read like any other.
- **Fonts.** A `ToUnicode` CMap first (code space ranges, `bfchar`, `bfrange` with a string or an
  array). Otherwise simple fonts (`Type1`, `TrueType`, `Type3`, `MMType1`) by their encoding:
  `StandardEncoding`, `WinAnsiEncoding`, `MacRomanEncoding`, `Differences` by glyph name; a
  non-symbolic font without an encoding uses `StandardEncoding`. Composite fonts (`Type0`) with
  `Identity-H` or an embedded CMap (`cidrange`, `cidchar`) split codes by their code space and
  take widths from `W` and `DW`. A simple font without `Widths` nor `MissingWidth` is given 600
  units for Courier and 500 for the others (BIcraft's estimate, only used to place text that follows in the same
  string).
- **Ruled lines.** Paths built with `m`, `l`, `h` and `re` (curves `c`, `v`, `y` only move the
  current point) and painted by `S`, `s`, `f`, `F`, `f*`, `B`, `B*`, `b`, `b*` give their
  straight horizontal and vertical segments, in user space, at least 2 units long (a thin filled
  rectangle is two lines); `n` (a clipping path) paints nothing. Colours and line widths are not
  read: a white line counts as a line.

## Rows and columns (BIcraft's rules)

The Learn page does not say how a page's text becomes its table; these rules are BIcraft's own:

- Glyphs whose baselines are within 0.35 of a font size are one row; rows run top to bottom.
- In a row, left to right, white space or a gap wider than 0.15 of a font size separates words
  (joined by one space); a gap of at least one font size starts another cell. A glyph drawn
  again over itself (a bold effect) is read once.
- Columns are the horizontal bands that the cells of rows with two cells or more cover
  (overlapping cells merge bands); a cell goes to the first band it overlaps, else the last band
  that starts before it; two cells in one band are joined by a space. A page without such rows
  is one column. A title or a paragraph line therefore lands in the band where it starts.
- Every cell is text, an empty one null; columns are `Column1`, `Column2`, …; a page without text
  (and without images) is an empty table.

## Tables in pages (BIcraft's rules)

No public text describes how Power Query finds tables in a page; these rules are BIcraft's own and
were not compared with Desktop:

- **Ruled grids first.** Horizontal and vertical lines that cross (within 2 units) form groups;
  in a group, line positions within 2 units of each other are one edge. A group with at least 3
  row edges and 3 column edges (two rows and two columns) is a grid, its cells the rectangles
  between consecutive edges; merged cells are not recognised, so their text lands in the grid
  cell containing it. Each glyph goes to the cell containing its middle (horizontally the middle
  of its advance, vertically its baseline plus 0.3 of its font size); a cell's text is its words
  in reading order, joined by spaces, an empty cell null. A grid without text is not a table. The
  text placed in a grid is not used again below.
- **Then aligned text.** The rest of the page's text in rows and cells (the rules above) gives
  blocks of consecutive rows at most 2.5 font sizes apart. A block starts at a row of two cells or
  more, whose cells are its first column bands. A row of several cells continues it when each
  cell overlaps at most one band and no two cells overlap the same band; bands widen to the cells,
  a cell beside every band starts a new one, and bands must not come to overlap. A row of one
  cell continues it when the cell overlaps exactly one band, but such rows at the block's end are
  left out. A block of at least two rows and two bands is a table, its cells placed in the bands
  as on the page table. A title or a paragraph line that crosses two bands ends a block.
- **Columns** are `Column1`, `Column2`, … of nullable text; the first row is not promoted to
  column names (the Learn page says nothing of headers; `Table.PromoteHeaders` does it).
- **Across pages** (`MultiPageTables`, true by default as the Learn page says): a page's first
  table continues the previous page's last table when both have as many columns and each column
  overlaps the other's; its first row is dropped when it equals the table's first row (a header
  printed again on each page). A table needs two rows on each page to be found, so a single row
  carried over to the next page is not joined.

## The result

`Pdf.Tables(pdf, options)` is a table of `Id`, `Name`, `Kind`, `Data`: one row per page, `Id` and
`Name` `Page001`, `Page002`, … (three digits at least), `Kind` "Page", `Data` the page's table;
then one row per table found, in page order and top to bottom, `Id` and `Name` `Table001`,
`Table002`, …, `Kind` "Table", `Data` the table. The Learn page's example shows the columns
`Name`, `Kind` and `Data` but no rows; BIcraft adds `Id` first, with the same value as `Name`, so
a navigation step can select a row by `Id`; that column and the order of the rows have not been
compared with Desktop.

## Get data (2026-12-15)

Get data's *PDF* entry, `source.navigate {kind: pdf, path}` (the kind a `.pdf` extension gives),
lists the pages and then the tables found, each item named by its `Id` (kind `Page` or `Table`)
with the query

```m
let
    Source = Pdf.Tables(File.Contents("C:\data\fruit.pdf"), [Implementation="1.3"]),
    Table001 = Source{[Id="Table001"]}[Data],
    #"Promoted Headers" = Table.PromoteHeaders(Table001, [PromoteAllScalars=true]),
    #"Changed Type" = Table.TransformColumnTypes(#"Promoted Headers",{{"Name", type text}, {"Amount", Int64.Type}})
in
    #"Changed Type"
```

the first row promoted when it reads as headers (text, no number) and the types detected, as the
other file Navigators do (`crates/data/src/m/navigate.rs`). The step names and the promotion are
BIcraft's choice: **not compared with Desktop's PDF Navigator**.

## Refused, with the reason

- **Encrypted files** (a trailer `/Encrypt`), even with an empty password: the whole call is
  refused.
- **Options.** `StartPage`, `EndPage` and `MultiPageTables` (a logical) are honoured;
  `EnforceBorderLines = true` is accepted, since ruled lines are always cell boundaries here.
  `Implementation = "1.3"`, the version Power BI Desktop's navigator writes, is accepted so that
  Desktop's queries run: BIcraft's own detection stands in for it, and its tables may differ from
  Desktop's (not compared; M results carry no warning, so this note is the only place that says
  so). Refused when set: any other `Implementation` (a version of Power Query's own detection,
  which BIcraft does not have), `EnforceBorderLines = false` (lines as one hint among others, which
  BIcraft does not do; the Learn page gives false as the default, so BIcraft's default behaves
  like true), and any other name. `EndPage` before `StartPage`, and a `MultiPageTables` or
  `EnforceBorderLines` that is not a logical, are errors.
- **A page whose text cannot be known** gives an error in its `Data` (the other pages still read),
  never text that may be wrong: a composite font without `ToUnicode`, a symbolic font's built-in
  encoding (`Symbol`, `ZapfDingbats`, an embedded symbolic font without `Encoding`), a glyph name
  with no known character, an encoding CMap built on another (`usecmap`), vertical writing
  (`Identity-V`, `WMode 1`), a damaged content stream (the text after the damage would be
  lost), a font the page does not define.
- **A page with images and no text** (a scanned page) gives an error in its `Data`: BIcraft does not
  read text from images.
- **Filters** `LZWDecode`, the TIFF predictor and the image filters (only image data uses them);
  a page whose content needs one gives the reason in its `Data`.

## Caps

Input files are hostile: objects in the cross-reference (2^20), bytes one stream decodes to (the
evaluator's source size, 256 MB by default) and all streams together (4 times that), objects
fetched plus content operators (50 million), pages (100 000), characters per page (the
evaluator's cell size, 1 MB by default), codes per CMap (2^20), nesting of objects (64), of
reference chains and nested fetches (16), of saved graphics states (256), of form XObjects (12)
and of the page tree (64). Reaching a cap stops the evaluation with the cap's message. Table
detection keeps the first 4096 ruled lines of a page (the others are not used), ignores a grid of
more than 65 536 cells and starts no aligned table of more than 256 columns.

## Left

Merged cells of ruled grids; tables whose rows are not separated by lines nor aligned (text
wrapped inside an unruled cell is two rows); a single row carried over to the next page;
`EnforceBorderLines = false`; rotated
pages (`/Rotate`) and rotated text are placed as drawn, not turned upright; the standard
security handler's decryption; `LZWDecode`; Type 3 glyph procedures and fonts' own programs
(their built-in encodings); predefined CJK CMaps' CIDs (widths then fall back to `DW`).
