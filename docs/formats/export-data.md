# Exports compared with Power BI Desktop (`visual.export_data`, `report.export_pdf`)

Status (G53, 2026-12-13): black-box observations of Power BI Desktop 2.160.1233.0 (Store),
display language French (fr-FR), on three synthetic PBIP projects `bicraft-cli` wrote (a table
visual on an M `#table` of eight, four and two rows; model culture en-US). Desktop opened each
project, refreshed it, exported the table visual's data (More options › Export data) and the
report to PDF (File › Export › Export to PDF), and saved the project after one change in the
Format pane. The files Desktop wrote stay outside the repository; only these facts are kept.

**Sources.** The observations above, 2026-12-13; the public PBIR `visualConfiguration` schema
(`crates/pbir/schemas/`) for the `visualHeader` property names.

## No per-visual "Export data" switch

Desktop 2.160 has no setting that turns off exporting one visual's data. The Format pane of a
table visual (Visual and General tabs, every card expanded: Properties and its Advanced options,
Title, Action buttons, Effects, Data format, Header icons, Tooltips, Alt text) has none, and the
visual's More options menu lists Export data without a switch. What controls exporting:

| Level | Setting | Stored as |
|---|---|---|
| Report | File › Options and settings › Report settings › Export data | `report.json` `settings.exportDataMode` (`AllowSummarized`, `AllowSummarizedAndUnderlying`, `None`) |
| Visual | Format › General › Header icons › Icons › More options (the header's ⋯, where Export data is) | `visual.json` `visual.visualContainerObjects.visualHeader[0].properties.showOptionsMenu` = `{"expr": {"Literal": {"Value": "false"}}}` (no selector) |

Turning More options off and saving wrote only that entry in the visual's file (Desktop also
moved the file's `$schema` to visualContainer 2.15.0 and wrote the visual's own filter cards, as
any save does). In Desktop's editing view the ⋯ still shows on that visual and Export data still
works: the header icons apply to reading view. BIcraft reads and writes the property like the
other `visualHeader` properties (`visual.format`, object `visualHeader`); it does not refuse an
export because of it.

## Export data (CSV)

Desktop's Export data went straight to a Save As dialog named `data.csv`, both when the report
allowed summarized data only and when it allowed underlying data too: Desktop 2.160 offered
neither the summarized/underlying choice nor XLSX. What the file holds:

| Property | Desktop 2.160 | BIcraft |
|---|---|---|
| Encoding, line ends | UTF-8 with a byte order mark, CRLF, last line ended | same |
| Header | the visual's column names (`Region`, `Total`; an aggregated column by its column name) | same |
| Rows | the visual's rows in its order, no total row; a text sort in Desktop's text order (below) | same since 2026-12-15 (was by characters) |
| Quoting | a field with a comma or a quote is quoted, quotes doubled | same |
| Text starting with `=` or `-` | a leading `'` (`'=Gloves`, `'-Pedals`; `+` and `@` not tried) | same; BIcraft also prefixes `+` and `@` |
| Blank | empty field | same |
| Empty text | `""` (a blank and an empty text both in a column: the blank first, empty, then `""`) | same since 2026-12-15 (was an empty field) |
| Boolean | `true`, `false` (a `"TRUE";"TRUE";"FALSE"` format string ignored) | same since 2026-12-13 (was `True`, `False`) |
| Date and date-time | `2025-06-30 00:00:00`, `2025-01-15 13:45:30`, whatever the format string (`dd/mm/yyyy` on the column or the measure ignored) | same since 2026-12-13 (was ISO: `2025-06-30`, `2025-01-15T13:45:30`) |
| Number without a format string | its exact shortest text with `.`: `12.345`, `0.03333333333333333`, `1000000`, `-1` | same |
| Number with a format string (column or measure) | formatted by it in the display culture, **without digit-group separators**: `#,0.00` → `1234,50`; `#,0` → `1234500`; `0.0%` → `0,1%`; `\$#,0.00;(\$#,0.00)` → `$1234,57`, `($0,50)`; `0.00E+00` → `1,23E+03`; `General Number` → `1234,567`; `0` → `1235` | same since 2026-12-13, in `format_culture` (default the model's culture, as `report.render`); the observed comma came from Desktop's French display, the models being en-US |

### Text order

Power BI Desktop 2.160.1233.0 (Store, French UI), 2026-12-15: a table visual over 90 synthetic
words (`cargo xtask oracle-gen fluentparts`, page Sort: mixed case, accents, ligatures, digits,
every ASCII symbol, spaces, an empty text, a blank, Greek, Cyrillic, Hebrew, Arabic, Thai, Hangul
and Han) sorted ascending by the word, exported with Export data
(`tools/render-oracle/export.mjs`). The recorded CSV is
`crates/engine/tests/desktop/export_text_order.json`. Desktop's order:

- the blank first, then the empty text;
- symbols, then digits, then letters; the ASCII symbols in code point order, except `+ < = >`,
  which come after `~`;
- `-` and `'` are passed over (`co-op` sorts as `coop`); of two texts equal without them, the
  one without them comes first;
- letters ignore case and accents first (`é` with `e`); `æ`, `œ`, `ß` sort as `ae`, `oe`, `ss`,
  `ø` as `o`; of two texts equal so far, the one without accents comes first;
- other scripts after Latin, in code point order (Greek, Cyrillic, Hebrew, Arabic, Thai), Hangul
  before Han;
- texts differing only by the case of a Latin letter are one value (the first spelling loaded);
  Greek `Ω` and `ω` stayed two values.

`bicraft_locale::collation` gives this order (a key of three levels: the letters' base, their
accents, the passed-over characters); the engine sorts text by it, so a table sorted by text, its
CSV and the other places that sort text through the preview engine follow Desktop.

#### DAX comparisons of text (Desktop 2.161.732.0)

Power BI Desktop 2.161.732.0 (Store, French UI; the Store had updated it), 2026-12-15: DAX queries
written by `cargo xtask oracle-gen fluentchecks` (`queries.json`) run on the engine of the
report it generates, through the public ADOMD.NET client (`xtask/interaction-oracle/replay.ps1
-Queries`): `<`, `=` and `==` between every pair of 118 texts of a table constructor (the 90
words above and 28 more: one letter with two different accents, Greek and Cyrillic in both cases,
ligatures against their letters, `-`, `'` and a space inside a word, a Latin digraph), `MINX`,
`MAXX` and a sorted `CONCATENATEX` over small sets that tie, `MIN`/`MAX` of the column, `TOPN`
both ways and `ORDER BY`. The answers are recorded as `crates/engine/tests/desktop/dax_text_order.json`.

- `<` orders texts as the export sorts them, with the accents compared from the left, a letter
  without accent first, then acute, grave, circumflex, diaeresis (`ee` < `eé` < `eè` < `ée` <
  `èe` < `êe` < `ëe`; `resume` < `resumé` < `résumé` < `rèsume`); `Ǆ` sorts as `dz`.
- `=` ignores case in every script (`Ωmega` = `ωmega`, `жук` = `ЖУК`, `Ǆ` = `ǆ`), treats a
  ligature as its letters (`ß` = `ss`, `straße` = `strasse`, `Œuf` = `oeuf`; the export's sort
  still puts the letters first, `oeuf` before `Œuf`), and keeps accents,
  `-` and `'` as differences (`ecole` < `école`, `coop` < `co-op`, `its` < `it's`). A blank
  equals the empty text under `=`, not under `==`; `==` agreed with `=` everywhere else.
- `MINX` and `MAXX` keep the first of equal values (`Œuf` for both over `Œuf`, `oeuf`); sorts keep
  equal values in their order; `MIN` of the column is the empty text (the blank left out).
- The engine wrote texts that differ only by ASCII case with the first one's spelling, in the
  column and in a table constructor alike (`Apple`, `APPLE` came back as `apple`; 110 distinct
  values of 118), while Greek, Cyrillic and `Ǆ` kept their spellings.

`bicraft_locale::collation::compare_without_case` is that comparison (the sort key without its
code-point level), and the DAX evaluator's `<`, `=`, `MIN`, `MAX`, `TOPN` and `ORDER BY` use
it. A column the DAX evaluator builds from a table constructor, and a calculated column it
computes, keep one spelling per value as a stored column does (`TextStorage` of the model's
culture: en-US, ASCII case only), the first met; `SELECTCOLUMNS` and the other functions copy
those values. Left: the order of accents other than acute, grave, circumflex and diaeresis was
not observed, nor the spelling of texts that differ only by ASCII case when a DAX function
computes them in a query (`SELECTCOLUMNS(T, "x", UPPER(…))`); BIcraft keeps those as computed.

`visual.export_data` writes CSV this way (`bicraft_locale::vb::format_ungrouped`); an
aggregation of a column (Sum, Average, Min, Max…) takes the column's format string, counts take
none (BIcraft's reading: the observed aggregated column had no format string). XLSX keeps typed
cells (numbers, dates as serial numbers): Desktop wrote no XLSX file to compare. The underlying
export and the `Applied filters:` row of an XLSX file could not be compared either.

## Export to PDF

Desktop wrote the PDF under the temporary folder's `Power BI Desktop\print-job-<guid>\` and
opened it with the PDF application. Compared by structure (the files' own dictionaries), on the
report of four pages, one hidden:

| Property | Desktop 2.160 | BIcraft `report.export_pdf` |
|---|---|---|
| Producer, version | PDFium, PDF 1.4 | BIcraft, PDF 1.7 |
| Pages | one per visible page in order; the hidden page left out | same |
| Page size | the report page at 0.75 pt per pixel **plus 18 pt on every side**: 1280 × 720 → 996 × 576 pt, 816 × 1056 → 648 × 828 pt | the report page at 0.75 pt per pixel, no margin: 960 × 540 pt, 612 × 792 pt (kept: the page is the report page) |
| Text | real text, Segoe UI subsets (`CIDFontType2`, `FontFile2`) with `ToUnicode`: extractable | same |
| Images | greyscale JPEG images used as soft masks (two per page) | vector paths; images only for pictures and parts too large to record |
| Tagged structure, outline, language, XMP metadata | none | `StructTreeRoot` with `MarkInfo`, an outline entry per page, `Lang`, PDF/UA identification (BIcraft's own additions, kept) |

No timing was compared.
