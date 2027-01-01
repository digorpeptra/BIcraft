# PDF files (`Pdf.Tables`, `crates/data/src/pdf/`)

Status (G108, 2026-12-12; G440, 2026-12-23): `Pdf.Tables` gives each page of a PDF file that opens without a password
as a row of a navigation table, the page's text in rows and columns, then the tables found inside
pages (`Kind` "Table": ruled grids and aligned text, joined across pages). Nothing here was compared
with Desktop: the reader is tested on files BIcraft's tests write and on mutated copies of them
(the `pdf_read` fuzz smoke test and fuzz target). Tried once by hand on 2026-12-23 on 2,076 tables
drawn at random by our own scripts (ruled wholly or in part, merged cells, stripes, wrapped text,
no line at all) and printed to PDF by Chromium 159 and ReportLab 5.2.0, files kept out of the
repository: 2,053 come out cell for cell, against 1,161 before the rules below; most of the others
have no line and rows too far apart to be sure of.

**Sources.** ISO 32000-1:2008 (*Document management — Portable document format — Part 1:
PDF 1.7*, as Adobe published it): §7.2–§7.5 (syntax, objects, filters, file structure,
cross-reference streams, object streams), §7.7.3 (page tree), §8.3–§8.4 (coordinate systems,
graphics state), §8.5 (path construction and painting), §8.8–§8.10 (images, form XObjects), §9.2–§9.10 (text state and operators,
simple and composite fonts, CMaps, `ToUnicode`), Annex D (the Latin character set and its codes
in the standard encodings); Adobe's public glyph naming conventions (the `uniXXXX`/`uXXXX`
forms, suffixes, ligature components); the Microsoft Learn page of `Pdf.Tables` (its syntax,
its options, their valid values and their defaults, and the `Name`, `Kind`, `Data` columns of its
example); Learn's page of the
[PDF connector](https://learn.microsoft.com/power-query/connectors/pdf) (rows of several lines are to
be put together by the user, `Table.FillDown` or `Table.Group`). The codes of the `Symbol` and
`ZapfDingbats` fonts (Annex D.5, D.6) were taken from ReportLab 5.2.0's tables (BSD-3-Clause) and their
characters from the Adobe Glyph List as fontTools 4.69.1 carries it (BSD-3-Clause); the widths of the
standard fonts were measured on Liberation Sans and Serif 2.1.5 (SIL OFL 1.1), drawn to the same
metrics: of 224 codes they agree with ReportLab's but for five signs (`¯`, `±`, `µ`, `·`, `÷`). The numbers
of the one-byte codes of the predefined CMaps are those of Adobe's open CMap resources (BSD-3-Clause), as
pdfminer.six 20221105 carries them. No PDF
library's code was read; no crate is used beyond `miniz_oxide` (already a dependency) for
`FlateDecode`. The plain letters of joined forms are the compatibility mappings of the Unicode Character Database.

## What is read

- **File structure.** The `%PDF-` header, cross-reference tables and cross-reference streams
  (with their PNG predictors), the `/Prev` chain, hybrid files' `/XRefStm`, object streams. A
  file whose cross-reference does not read, or does not lead to the catalog, is rebuilt from its
  `n g obj` headers (a later definition wins) and its last `trailer` (else an xref stream's
  dictionary, else the first `/Type /Catalog`).
- **Filters.** `FlateDecode` (zlib, or raw deflate when the header is missing; a wrong checksum
  alone is accepted) and `LZWDecode` (`EarlyChange` 0 and 1), their PNG predictors 10–15 and TIFF
  predictor 2 (8-bit components), `ASCIIHexDecode`, `ASCII85Decode`, `RunLengthDecode`.
- **Pages.** The page tree in order, with inherited `Resources`; `StartPage` and `EndPage`
  (whole numbers from 1) select pages. `Contents` as one stream or an array of streams.
- **Text.** The graphics state (`q`, `Q`, `cm`), the text state (`Tc`, `Tw`, `Tz`, `TL`, `Ts`,
  `Tf`), positioning (`Td`, `TD`, `Tm`, `T*`), showing (`Tj`, `TJ` with its adjustments, `'`,
  `"`), form XObjects (`Do`, with their `Matrix` and `Resources`, 12 levels at most). Every
  glyph is placed in user space from its font's width. Invisible text (`Tr 3`, as on pages with
  a recognised text layer) is read like any other.
- **Fonts.** A `ToUnicode` CMap first (code space ranges, `bfchar`, `bfrange` with a string or an
  array). Otherwise simple fonts (`Type1`, `TrueType`, `Type3`, `MMType1`) by their encoding:
  `StandardEncoding`, `WinAnsiEncoding`, `MacRomanEncoding`, `Differences` by glyph name (the Latin
  set, the `Symbol` font's names, the `ff` ligatures); the standard fonts `Symbol` and `ZapfDingbats`
  by their own encodings; a non-symbolic font without an encoding uses `StandardEncoding`.
  Composite fonts (`Type0`) with `Identity-H`, an embedded CMap (`cidrange`, `cidchar`, over the one that
  `usecmap` or `UseCMap` names) or a predefined one split codes by their code space and take widths from
  `W` and `DW`. A simple font without `Widths` nor
  `MissingWidth` (the 14 standard fonts may leave them out, and common libraries do) is given its own
  widths: Courier's 600, Helvetica's and Times' by character, 500 for what these do not have.
- **Ruled lines.** Paths built with `m`, `l`, `h` and `re` (curves `c`, `v`, `y` only move the
  current point) and painted by `S`, `s`, `f`, `F`, `f*`, `B`, `B*`, `b`, `b*` give their
  straight horizontal and vertical segments, in user space, at least 2 units long (a thin filled
  rectangle is two lines); `n` (a clipping path) paints nothing. Colours and line widths are not
  read: a white line counts as a line. Lines that continue one another are one.
- **Which way the page reads.** Each glyph has the direction its text runs in. The page is read in
  the direction, among the four right angles, that most of its characters run in: a landscape table
  drawn sideways reads upright, whether or not the page's `Rotate` entry turns it. Text that runs
  another way (a header turned to save room, a stamp across the page) is kept apart: turned by a
  right angle inside a ruled cell, it is that cell's text, read in its own direction; elsewhere it is
  in no table, and closes the page's rows, one row per line.

**The encoding a font program carries** (2026-12-31, `builtin.rs`): when the file names no base encoding, that of the embedded
program, as TeX's fonts need: the `Encoding` array of a Type 1 program (Adobe Type 1 Font Format, 2.2), or the encoding and
charset of a Compact Font Format one (Adobe Technical Note 5176, sections 12 and 13). `Differences` go over it.
A symbolic TrueType font (`truetype.rs`) is read as §9.6.6.4 says: a code's glyph by the (3, 0) subtable of `cmap`, at the code
or at `0xF000`, `0xF100`, `0xF200` more, else by the (1, 0) one; and the glyph's character, which that section does not give, by a
Unicode subtable, else by the glyph's name in `post` (OpenType specification, `cmap` and `post`). A composite font without
`ToUnicode` has its glyphs named the same way, or by the charset of a Compact Font Format program whose glyphs have names;
`CIDToGIDMap` tells which glyph a CID is. A program that names nothing leaves the page refused.

**The predefined CMaps of Chinese, Japanese and Korean** (`cjk.rs`; ISO 32000-1, table 118) are read by the character set their names say:
UTF-16 for `Uni…`, else the code page (`codepage.rs`). None of Adobe's tables is in BIcraft. Each code was compared once with those of its
open CMap resources (BSD-3-Clause): the other characters are forms of the same one (`‖` and `∥`, an older and a newer form of a
character), and none of the widths of one-byte codes is another's. A code of two bytes has the width of a full character, `DW`, its CID not being
known. In `83pv-RKSJ`, `90pv-RKSJ`, `Add-RKSJ`, `Ext-RKSJ`, `RKSJ` and `KSCpc-EUC` only the rows of the national standard are read, as makers put
characters of their own in the others; `CNS-EUC` and `KSC-Johab` are not read.

**Text nobody sees is left out** (2026-12-31): outside the crop and media boxes, outside the clipping path (the rectangle around it), in a layer that
is off when the file opens (§8.11), or white with nothing painted under it. A page whose text is all white keeps it: its ground was not seen. Text
drawn without ink (rendering mode 3), which scanned pages carry over their picture, is read.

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
- Text of Arabic, Hebrew and the other scripts written from right to left is put in the order it is read in, as below.
- Every cell is text, an empty one null; columns are `Column1`, `Column2`, …; a page without text
  (and without images) is an empty table.

### Text from right to left

A page draws such letters by their place on the paper, so a line taken from the left has its words reversed. `reading.rs`
undoes the order in which the Unicode Bidirectional Algorithm (UAX #9) shows a line:

- a page most of whose letters run from right to left is read from the right: its words, the cells of one line joined in
  a band or a ruled cell, and the numbers of a cell without letters, whose sign is at the left end on paper (`15.2-` is `-15.2`);
- a Latin name and a number keep their order inside (`12/05/2026`, `1,234.50`, `Excel 2016`), a per cent or currency sign
  its number; after an Arabic letter these signs are on the other side of the number, as the algorithm has it;
- elsewhere each stretch of right-to-left letters is turned where it stands;
- a bracket drawn for its opposite is the one written, whichever of the two the file names;
- joined forms (U+FB1D to U+FBFF, U+FE70 to U+FEFC) are plain letters, and a mark follows its letter.

The columns stay those of the paper, from left to right. A name and a number side by side on a line may have been written in
either order: both draw the same. Tried on 2027-01-01 on tables in Hebrew and Arabic printed by LibreOffice and by
Chromium 159: every cell is the text that was written, but for an Arabic per cent sign typed before its number.

## Tables in pages (BIcraft's rules)

No public text describes how Power Query finds tables in a page; these rules are BIcraft's own and
were not compared with Desktop. A table that cannot be found surely is not given: its text is on the
page's row.

### Ruled grids

- **The grid.** Horizontal and vertical lines that cross (within 2 units) form a group, with the
  horizontal lines that go on above or below them, as long as they are, one line of text apart. In a
  group, line positions within 2 units of each other are one edge; where at least half of the lines
  across run 4 units or more past the outermost line (a table with inner borders only), their ends are
  an edge too. The cells are the rectangles between consecutive edges. A side of a cell is *drawn*
  when lines cover at least half of it.
- **Main and short edges.** An edge drawn along at least half of the grid is a main one, and so is
  every edge of a grid ruled throughout (at least 70 % of the sides between its cells are drawn).
  The others are short: a line under the header only, above a total, the side of a bar.
- **`EnforceBorderLines = true`**: lines are cell boundaries, and nothing else is. Cells with no line
  between them are one merged cell.
- **`EnforceBorderLines = false`**, the default: lines are one hint among others.
  - *Merged cells.* Where a main edge is not drawn, the cells on both sides are merged. Two texts at
    least one font size apart on one line of such a cell keep their columns (a total's row without
    vertical lines), and lines of text as far apart as the rows keep their rows.
  - *Short edges* cut the whole table. A run of words that crosses one stays whole, in the first
    column it touches.
  - *Columns the lines leave out.* A ruled column whose cells each hold one line of text is cut into
    the columns these lines up in (the rule of aligned text below, over at least two lines, which are
    at least half of them; a header over them all is let through).
  - *Rows the lines leave out.* A ruled row is cut into its lines of text when these are records: a
    column holds only numbers (a digit, no letter), one per line, at least three, starting on the
    row's first line or found on at least half of its lines, and the first column with text has text
    beside each. In a grid of at most three rows, two lines are enough when every column with text has
    it on both. Another line of the row (a description that wraps) is a row of its own, as Learn's
    page of the connector expects.
  - *Rows outside the lines.* Where vertical lines are missing from at least 30 % of the rows (stripes
    under every other row, boxes around the header only), the line of text just above the grid and the
    one just below, at most a row's height away, are rows of it when their cells are in different
    columns.
- **Merged cells** put their text in their first cell (top left), the others null, so
  `Table.FillDown` completes a group's rows wherever its label is drawn.
- **Text in cells.** A glyph goes to the cell containing its middle (horizontally the middle of its
  advance, vertically its baseline plus 0.3 of its font size); a cell's text is its words in reading
  order, joined by spaces, an empty cell null. The text placed in a grid is not used again below.
- **Not a table**: fewer than two rows or two columns, no text, more than 65,536 cells, text in at
  most half of the columns. Nor is a grid in which at most half of the rows with text have it in two
  columns or more (the labels of a chart, of a diagram), unless it has no short edge and one column
  has text in more than half of these rows (a form left blank); with short edges, more than half of all
  rows must have text too.

### Aligned text

The rest of the page's text in rows and cells (the rules above) gives blocks of consecutive rows at
most 2.5 font sizes apart, or 6 when one horizontal line (or two within 4 units) runs between them
along both. A block starts at a row of two cells or more, whose cells are its first column bands. A
row of several cells continues it when each cell overlaps at most one band and no two cells overlap
the same band; bands widen to the cells, a cell beside every band starts a new one, and bands must
not come to overlap. A row of one cell continues it when the cell overlaps exactly one band, but such
rows at the block's end are left out. A block of at least two rows and two bands is a table, its
cells placed in the bands as on the page table. A title or a paragraph line that crosses two bands
ends a block. Text set in columns, as in a newspaper, is not a table: more than half of the block's
cells are at least five words that fill 70 % of their column.

Three rules more since 2026-12-31, for tables without lines:

- **Rows set wide**, up to 6 font sizes apart, are rows when they follow one another at one distance (within a tenth) with as
  many cells: over three lines of three cells or more, or four of two.
- **A cell's text that goes on under itself** joins its row, when the lines of a cell are closer than the rows are to one another by
  30 % at least all along the block, leave a column empty, start in no column that is empty above, and hold no number.
- **A row alone at the top of the next page** continues the table before it when it has three cells or more over the same columns
  and a number in each column of numbers, one at least: a running title has not.

### Columns and pages

- **Columns** are `Column1`, `Column2`, … of nullable text; the first row is not promoted to
  column names (the Learn page says nothing of headers; `Table.PromoteHeaders` does it).
- **Across pages** (`MultiPageTables`, true by default as the Learn page says): a page's first
  table continues the previous page's last table when both have as many columns and each column
  overlaps the other's; its first row is dropped when it equals the table's first row (a header
  printed again on each page). A single ruled row above everything else found on a page continues
  the previous page's last table when its column edges are the same (within 2 units).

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

`source.navigate`'s `pages` and the form's **Pages** field read some pages only (`3`, `3-7`, `3-`; `StartPage` and `EndPage` in the query, 2026-12-31).

## Refused, with the reason

- **Files that ask for a password**, or that a certificate protects: the whole call is refused. Those encrypted with an empty password, which
  every reader opens, are read since 2026-12-31 (`crypt.rs`; §7.6, and ISO 32000-2 §7.6.4 for revision 6): RC4 of 40 to 128 bits, AES of 128
  and 256. Tested on files that `pikepdf` encrypted.
- **Options.** `StartPage`, `EndPage`, `MultiPageTables` and `EnforceBorderLines` are honoured.
  `Implementation = "1.3"`, the version Power BI Desktop's navigator writes, is accepted so that
  Desktop's queries run: BIcraft's own detection stands in for it, and its tables may differ from
  Desktop's (not compared; M results carry no warning, so this note is the only place that says
  so). `"1.2"` and `"1.1"`, the older versions Learn lists, are refused by name: they ask for the
  results of an older detection of Power Query's, which BIcraft does not have. Any other
  `Implementation` is an error, and any other option refused by name. `EndPage` before `StartPage`,
  and a `MultiPageTables` or `EnforceBorderLines` that is not a logical, are errors.
- **A page whose text cannot be known** gives an error in its `Data` (the other pages still read),
  never text that may be wrong: a composite font without `ToUnicode` or a symbolic TrueType font whose
  program does not name its glyphs, `MacExpertEncoding`, a glyph name with no known character, an
  encoding CMap built on one that is not read, a character a file adds to a predefined CMap, vertical writing
  (`Identity-V`, `WMode 1`), a damaged content stream (the text after the damage would be
  lost), a font the page does not define.
- **A page with images and no text** (a scanned page) gives an error in its `Data`: BIcraft does not
  read text from images.
- **Filters** of images (`DCTDecode`, `CCITTFaxDecode`, `JBIG2Decode`, `JPXDecode`), and `Crypt`;
  a page whose content needs one gives the reason in its `Data`.

## Caps

Input files are hostile: objects in the cross-reference (2^20), bytes one stream decodes to (the
evaluator's source size, 256 MB by default) and all streams together (4 times that), objects
fetched plus content operators, characters shown and pairs of lines compared (50 million), pages
(100 000), characters per page (the evaluator's cell size, 1 MB by default), codes per CMap (2^20),
nesting of objects (64), of reference chains and nested fetches (16), of saved graphics states (256),
of form XObjects (12) and of the page tree (64), and the evaluation's own deadline (120 s by
default). Reaching a cap stops the evaluation with the cap's message. A page that draws more than
65,536 lines, or 4,096 once those that continue one another are joined, gives no ruled table: a grid
read in part would be a wrong one. No aligned table has more than 256 columns.

## Left

In [G440](../gaps-open.md#g440-tables-read-from-pdf-files-what-is-left-2026-12-23).
