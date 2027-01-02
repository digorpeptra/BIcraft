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

**Underlying data** groups what it reads, as a model has no row key: rows equal in every exported column are written once. The answer has a warning then, and `rows_behind`, how many rows are behind the visual,
where they can be counted. Whether the Power BI service writes each of them is not known (G53).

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
(`oracles/render-oracle/export.mjs`). The recorded CSV is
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
report it generates, through the public ADOMD.NET client (`oracles/interaction-oracle/replay.ps1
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

Power BI Desktop 2.161.732.0 (Store, French UI), 2026-12-17, same method on a second model we
generated (`cargo xtask oracle-gen daxcase`: one imported table `Words` of 322 texts, the 118
above plus each letter with the other accents and its capital, `ı`, `İ`, a decomposed accent,
Greek and Cyrillic case pairs). The answers are recorded as
`crates/engine/tests/desktop/dax_text_case.json`.

- Accents on one letter compare, after the letters, in this order: acute, grave, dot, circumflex,
  diaeresis, caron, breve, macron, tilde, ring, ogonek, double acute (`ax` < `áx` < `àx` < `âx` <
  `äx` < `ăx` < `āx` < `ãx` < `åx` < `ąx`; `ex` < `éx` < `èx` < `ėx` < `êx`), cedilla after caron
  and tilde (`čx` < `çx`, `ñx` < `ņx`), stroke last (`őx` < `øx`, `ļx` < `łx`, `ďx` < `đx`).
  `ı` sorts between `i` and `í`, `İ` as `i` with a dot (between `ì` and `î`). A letter followed by
  a combining acute equals the precomposed letter under `=`. `ά` sorts next to `α` (`α` < `ά` <
  `αβγ`), `ς` equals `σ` and `Σ`; `ё` sorts next to `е` (`еж` < `ёж` < `жук`), `ґ` after `г`,
  `і` and `ї` between `и` and `й`. `MINX`, `MAXX` and `ORDER BY` follow the same order.
- Texts a query computes take one spelling per stored value, the first met, in every column it
  builds: `SELECTCOLUMNS(…, SWITCH(…, "apple", "Apple"))`, `IF(…, UPPER("apple"), "apple")` and
  `UNION({"apple"}, {"APPLE"})` came back as `apple` twice; Greek and Cyrillic kept their case.
  `INTERSECT` of two computed tables spelled the rows it kept as the second table spells them
  (`INTERSECT(<"apple", "Apple">, {"ω", "APPLE"})` gave `APPLE` twice), a model column its own.
- A model column compared with a constant (a literal, a variable holding one, `"ЖуК" & ""`)
  by `=`, `==`, `<>` or `IN` matches texts as the column stores them (en-US: equal up to ASCII
  case only), in `FILTER`, a filter argument of `CALCULATETABLE` and a row context alike:
  `Words[Word] = "ωmega"` kept `ωmega` and not `Ωmega`, `= "STRAßE"` kept `straße` and not
  `strasse`, `= "Ñandu"` nothing; `CONTAINS`, `CONTAINSROW`, `"x" IN VALUES(Words[Word])` and
  `LOOKUPVALUE` with a constant did the same. `TREATAS` and `INTERSECT` always did (also with a
  value read from a row). A value that is not a constant (`[W]` of an outer row,
  `MINX(…)`, `SELECTEDVALUE(…)`), a computed text on the column's side (`UPPER(Words[Word])`,
  `Words[Word] & ""`), a computed table (`"ω" IN {"Ω"}`, `CONTAINS` of a `SELECTCOLUMNS`) and
  ranges (`>=`, `<=`) compare by `=`, case ignored in every script. `TOPN`'s ties are `=`'s
  (`TOPN(1, …)` over `ω`, `Ω`, `ωa` gave `ω` and `Ω`).
- `VALUES` of a table expression is refused.

Power BI Desktop 2.161.732.0 (Store, French UI), 2026-12-17, same method on a third model we
generated (`cargo xtask oracle-gen daxmore`: table `Words` of 164 texts, each of 29 combining
marks after `a`, `c` and `e` before the same tail, 39 precomposed letters of those bases, several
marks on one letter in both orders, accents on two letters of one text, marks after no letter;
table `Pairs` of ten rows of two text columns). The answers are recorded as
`crates/engine/tests/desktop/dax_text_more.json`.

- A combining mark weighs on the letter before it, in this order: acute, grave, dot,
  circumflex, diaeresis, caron, breve, macron, tilde, ring, ogonek, cedilla, double acute, short
  stroke and long solidus overlays, hook above, double grave, inverted breve, horn, dot below,
  diaeresis below, ring below, comma below, circumflex below, tilde below, macron below,
  perispomeni, ypogegrammeni, the same on `a`, `c` and `e`; so cedilla comes after ring
  (`åx` < `a` + U+0327 `x`, `c` + U+030A `x` < `çx`). U+034F counts for nothing (`a` U+034F `x` =
  `ax`).
- Several marks on one letter weigh as the sum of their weights, in either order: `ǻ` = `a` +
  U+030A + U+0301 = `å` + U+0301; `a` + U+0301 + U+0327 = `a` + U+0327 + U+0301; `ḉ` = `ç` +
  U+0301; `e` + U+0302 + U+0301 = `ế` = `e` + U+0335; `ê` + U+0323 after `e` + U+0331. These sums
  fall among the single marks (`ǻ` and `ḉ` between the long solidus and the hook above).
- The precomposed letters equal their decomposed forms (`ǎ`, `ȧ`, `ȁ`, `ȃ`, `ḁ`, `ȩ`, `ẽ`, `ẹ`,
  `ȅ`, `ȇ`, `ḙ`, `ḛ`), except `ả` and `ẻ` (right after the letter with U+0309), `ạ` (equal to `a`
  + U+0324, while `ẹ` equals `e` + U+0323) and `ệ` (after `ê` + U+0323).
- Accents on two letters compare from the left: `ca` < `cá` < `cå` < `ca` + U+0327 < `ća` <
  `ćå` < `čå` < `c` + U+030A `a` < `ça` < `çå`. A mark after no letter weighs in a place of its
  own: `x` < `x` + U+0301 < `-` + U+0301 `x` < U+0301 `x` < `xx`; a digit carries a mark as a
  letter does.
- The stored column keeps a decomposed text apart from its precomposed one (161 values of 164:
  only texts differing by ASCII case were one), and compared with a constant matches it as
  stored: compared with `éx` it kept `éx` only, with `e` + U+0301 `x` it kept `e` + U+0301 `x`
  and `E` + U+0301 `x`; `Words[Word] & ""` compared by `=` kept all three.
- `ORDER BY Words[Word]` in this run (and in the `daxcase` run) sorted otherwise than `<`, but
  that order was not Desktop's: the model was a file BIcraft wrote, opened without loading the
  tables again, and the engine sorted the column by the order the file held, BIcraft's writer's
  (see the next run).
- Tuples on the left of `IN` follow the one-column rule when every item does: `(Pairs[A],
  Pairs[B]) IN {("X", "y")}` matched texts as the columns store them (`("Ω", "Ж")` matched no row
  holding `Ω`, `ж`), in `FILTER` and `CALCULATETABLE` alike, as did `("Ω", "Ж") IN
  SUMMARIZE(Pairs, Pairs[A], Pairs[B])`, `CONTAINS` over two columns and `TREATAS`. One
  computed item made the whole tuple compare by `=` (`(UPPER(Pairs[A]), Pairs[B]) IN {("Ω",
  "Ж")}` kept `ω, Ж` and `Ω, ж`), as did an outer row's values (`{([p], [q])}`) and constants on
  both sides (`("ω", "Ж") IN {("Ω", "ж")}`, `("straße", "y") IN {("STRASSE", "Y")}`).
- A variable counts as a constant only when its own expression is one: `VAR v = UPPER("ω")`
  matched the column's `Ω` only, while `VAR v = UPPER(Pairs[A])` in a row context, `VAR v =
  MAXX(FILTER(Pairs, …), Pairs[A])` and `VAR v = UPPER(MAXX(…))` compared by `=` (`ω` and `Ω`;
  `straße` and `strasse`), in `FILTER`, `CALCULATETABLE`, `IN` and `CONTAINS` alike.
- `VALUES`, `ALL` and `ALLNOBLANKROW` refused every table expression and a variable holding a
  table, and took a table's name, a query table's or a column
  ([dax-functions.md](dax-functions.md#values-all-and-allnoblankrow-take-a-reference)).

#### A stored text column's own sort (Desktop 2.161.732.0)

Power BI Desktop 2.161.732.0 (Store, French UI), 2026-12-17, on a fourth model we generated
(`cargo xtask oracle-gen daxcol`: table `Words` of 1,409 texts, the `daxmore` and `daxcase` ones,
`o` with each of 28 combining marks, with every ordered pair of two different marks and five
sets of three in every order, each mark after a capital and after no letter, U+034F in several
places, marks after `-`, `'`, a space and a digit; two pages with a table visual of the column
sorted ascending and descending). The report was opened in Desktop, the model loaded again by a
full refresh through the public ADOMD.NET client (`oracles/interaction-oracle/refresh.ps1`), then
`ORDER BY Words[Word]` both ways, `MIN`, `MAX`, `MINX`, `MAXX`, `TOPN` and a sorted
`CONCATENATEX` over the column and over twelve pairs of its values ran (`replay.ps1 -Queries`),
and each page was exported with Export data (`oracles/render-oracle/export.mjs`). The answers are
recorded as `crates/engine/tests/desktop/dax_text_col.json`, with the order the same queries gave
before the refresh.

- Before the refresh the column sorted in the order BIcraft's PBIX writer stored then, for
  every one of the 1,383 values: the engine reads a column's sort order from the file until it
  loads the table itself. The earlier runs' column sorts were that order.
- 2026-12-17, same Desktop: the model written again once BIcraft's writer stored the order below
  (`written_*` in the same file), opened without a refresh. `ORDER BY` both ways, both visuals
  and their exports gave exactly the order the file holds, the blank first ascending and last
  descending, which is the after-refresh order up to texts equal under `=`. `MIN`, `MAX`,
  `MINX`, `MAXX` and `TOPN` over the column and the pairs differed from their after-refresh
  answers only between such texts (`''` and U+034F, `ax` and `a` U+034F `x`, `Úx` and `úx`),
  following the stored order.
- After the refresh `ORDER BY` ascending, the visual sorted ascending and its export gave one
  order, and the descending ones its exact reverse. It is `<`'s order: texts equal under `=`
  (`ax` and `a` U+034F `x`, `Úx` and `U` + U+0301 `x`) sit together, in an order that changed
  between two loads of the same file. Greek and Cyrillic sort as `<` does (`α` < `ά` < `Ά` <
  `αβγ`; `иод` < `і` < `ї` < `йод`), the Latin Extended letters next to their base letters.
- Two or three marks on one letter weigh as the sum of the single marks' weights, so the pairs
  interleave with the single marks and with each other (`ǫ` + U+0301 among the pairs of two
  marks above, `o` + U+0302 + U+0323 among those of a mark above and one below). The sums fit
  one set of weights: ogonek as acute + grave, cedilla as acute + dot, double acute as grave +
  dot, the overlays above the double acute, horn + hook above as perispomeni; `ø` sorts in one run
  with the pairs of marks above of the same sum (`ǒ` + U+0300, `ö` + U+0307, `ŏ` + U+0301 and
  `Ø` interleaved with it).
- A mark after no letter sorts after the same mark on a letter; at the start of a text after
  one following `-` or `'` (`x` < `x` U+0301 < `-` U+0301 `x` < U+0301 `x` < `xx`).
- `MIN`, `MAX`, `MINX`, `MAXX`, `TOPN` and a sorted `CONCATENATEX` over the column's values
  follow that order, ties included: of two values equal under `=`, `MIN` and `MAX` gave
  different ones and `TOPN(1)` one row.

`TextOrder::compare_without_case` (`bicraft_locale::collation`) is that comparison (the sort key
without its code-point level), and the DAX evaluator's `<`, `=`, `MIN`, `MAX`, `TOPN` and `ORDER BY` use
it. The columns the DAX evaluator builds (a table constructor, `SELECTCOLUMNS` and `ADDCOLUMNS`
columns that are not a model column's, `UNION`'s), and a calculated column it computes, keep one
spelling per value as a stored column does (`TextStorage` of the model's culture: en-US, ASCII
case only), the first met; `INTERSECT` takes the second table's spelling where neither column is
a model column's. `DISTINCT` and `VALUES` of a table, the groups of `SUMMARIZE` and `GROUPBY`,
the rows `INTERSECT` and `EXCEPT` match, the values `TREATAS` and a table of values used as a
filter look up in a column, and a model column against a constant (`=`, `==`, `<>`, `IN`,
`CONTAINS`, `CONTAINSROW`, `LOOKUPVALUE`) go by that same storage identity
(`TextStorage::equivalence_key`); every other comparison by `=`. A tuple on the left of `IN`
decides item by item, and a variable counts as a constant only when its expression reads no
column, measure, table or such variable, whichever path evaluates the comparison (the storage
engine's paths over a column of 64 values or more matched such a variable as a constant until
G243). The rows window functions, `NATURALINNERJOIN`, `NATURALLEFTOUTERJOIN`, `TOPNSKIP`,
`SUBSTITUTEWITHINDEX` and `ADDMISSINGITEMS` tell apart go by the storage identity too, and so
does whatever names a value of a column outside DAX: the values a visual's filters, slicers and
selections list and the texts they compare with by "is" (constants in the query of a visual), the
items a click selects, highlights or expands, the members of a visual calculation's axis, each
value's sort-by value, the values of a list group, and the checks of keys, sort-by columns and
relationships. A visual calculation orders and compares texts as DAX's `<` and `=`. The collation
weighs combining marks as above, several
on one letter adding up, and the DAX validator refuses `VALUES`, `ALL` and `ALLNOBLANKROW` of a
table expression. The weights are those the `daxcol` run fits (the hook above, double grave,
inverted breve, horn and the marks below weigh from one base, which any value from 139 to 149
fits; 144 is BIcraft's pick), and a mark after no letter
weighs above every mark on a letter, more at the start of the text. A stored column's own sort
(`ORDER BY` a model column, a visual sorted by it, its export, `MIN` and `MAX`, in the storage
engine and the general evaluator alike)
is that order with texts equal under `=` ordered by code point (`TextOrder::sort_key`), where
Desktop's order of such texts changed between loads. BIcraft's reading where
nothing was observed: the other combining marks after the observed ones, a `VAR` nested in a
variable's expression taken as reading data. Left: over a column's values equal under `=`, `TOPN` keeps
both and `MINX`, `MAXX` and a sorted `CONCATENATEX` keep them in the order met, where Desktop
ranked them by the column's own order.

**The model's language.** Everything above was observed on en-US models. Desktop sorts a column of
a model in another language in that language's order (Power BI Desktop 2.161.851.0, 2026-12-22,
[vertipaq-system-tables.md](vertipaq-system-tables.md), 5;
`crates/engine/tests/desktop/text_languages.json`): `cote`, `côte`, `coté` in fr-FR and fr-CA
(accents compared from the end), `ILIK`, `ışık`, `ilik` in tr-TR; es-ES, pl-PL, en-GB and de-DE
gave the default order for the accents compared. BIcraft orders every text by the model's
language (`TextOrder::for_culture`, the collation its PBIX writer stores): `ORDER BY`, `MIN`,
`MAX`, `TOPN`, ranks and window functions, a visual's rows, legend and matrix columns, visual
calculations, slicers, the Data view and exports, and the comparisons `<`, `<=`, `>` and `>=`. Since
2026-12-23 the lists of values of an en-US model (the Data view, legends, matrix columns, slicers) go
by this order too, as its sorted tables did, and so do the web page and the rows the app sorts itself.
`=`, `==`, `<>`, `IN`, groups and relationships are the same in every language. Not observed:
`<` and `=` between texts of a model in another language; the visuals of languages other than
those named here.

BIcraft's PBIX writer stores that same order as a column's sort order (the collation of the
model's language; the DAX functions above are its sort key), so a file it writes sorts in
Desktop, before and after a refresh, as Desktop sorts the column itself, up to texts equal under
`=`. Whether the 2.160 export above came from a refreshed model was not recorded; its 84 texts
sit in the same order under the writer's earlier order, the earlier DAX order and this one, so
the list holds either way.

`visual.export_data` writes CSV this way (`bicraft_locale::vb::format_ungrouped`); an
aggregation of a column (Sum, Average, Min, Max…) takes the column's format string, counts take
none (BIcraft's reading: the observed aggregated column had no format string). XLSX keeps typed
cells ([below](#xlsx-read-by-other-programs-2026-12-24)): Desktop wrote no XLSX file to compare. The underlying
export and the `Applied filters:` row of an XLSX file could not be compared either.

BIcraft also writes a `'` before a column's name that starts with one of the four signs, a measure's text,
and a text whose sign comes after tabs or line breaks (2026-12-24): LibreOffice 24.2 ran a measure named
`=Head` and a measure's `=1` as formulas. `query.export` writes its texts, names and empty texts the same way.
Whether Desktop guards these was not observed. A table copied in the app (a visual's cells, the Data view, a command's
answer) has the `'` too, but not a signed amount, nor one cell copied alone.

## Exported as shown (G646, 2026-12-24)

One visual gives its values through its drawing (the app, the PNG and PDF files, the copied cells), `visual.rows`, the HTML
viewer and the files of `visual.export_data`. They were compared on random reports
(`crates/engine/src/export_agree_tests.rs`; the viewer in `viewer_templates_tests.rs`). The rules, BIcraft's own where
Desktop was not observed:

| | Rule |
|---|---|
| Rows | the visual's, in its order. A visual with visual calculations, "Show value as", an axis sorted by a value over several fields, or items with no data is evaluated as itself (its rows, columns and legend are what those read), any other as a table of its fields. Where the axis' order cannot be computed (too many rows), the rows come in the order of their own values, with a warning |
| Levels | of a hierarchy, those the visual shows: the one drilled to, or all it is expanded to (2026-12-26; every level before) |
| Columns | those shown, under the names shown (a rename, a translated caption, `%GT Sum of X`); a field the visual hides, as a visual calculation's input can be, is left out |
| Format of a number | the field's own in the visual (Data format, a percentage of a total), else the value's dynamic one, else the measure's or column's, a hierarchy level's included |
| Named number formats | `Currency`, `Fixed`, `Standard` and `Percent` are drawn as `FORMAT` writes them (they were drawn as if there were no format) |
| Commas after the last decimal (`#,0.0,"K"`) | divide by 1,000, as in the drawing; DAX's `FORMAT` ignores them |
| Rounding | the drawing's: half away from zero on the number's shortest decimal form (128102.85, reached by a product just under it, is `128102.8`), where `FORMAT` rounds its first 15 digits. A format string the drawing leaves to `FORMAT` (scientific, literal text, a section of its own) rounds as `FORMAT` in both |
| `#,0.###` of 18 | `18`; `FORMAT` gives `18.`. In a workbook the reader's program writes its own point |
| A section for zero (`+0.0;-0.0;none`) | drawn too |
| A text that reads as a date (`FORMAT(…, "yyyy-mm-dd")`) | text everywhere, when all the measure's values are texts |
| A number without a format string | drawn with two decimals at most, exported exactly |
| Cuts | the CSV file's rows, the workbook's rows, a matrix's 150,000 values and 16,384 columns, 1,000 columns: each with a warning. A copy of more than 20,000 cells says how many it leaves out. The window that asked for the file shows every warning (2027-01-02; before, a fixed sentence about the format's limit) |

## XLSX read by other programs (2026-12-24)

Sources: ECMA-376 Part 1 (§18.3.1.4 cells, §18.8.30 number formats, §22.9.2.19 escaped characters), Microsoft Support's
"Excel specifications and limits", and a synthetic report exported by BIcraft, read by LibreOffice 24.2, openpyxl 3.1.5
and pandas 3.0.5. Excel itself was not tried. The rules are BIcraft's own.

| In the report | In the cell | Why |
|---|---|---|
| A number with a format string | the number, with that format (`0.0%`, `$#,0.00;($#,0.00)`, `#,0.00" €"`); a dynamic format string per value | it was shown as `0.1234`. `bicraft_locale::cellformat` translates the string: words quoted, `Currency` with the culture's symbol |
| A date or a time with a format string | the serial number, with that format; minutes written `n` become `m` | dates were always shown as the reader's short date |
| A format a spreadsheet has no token for (quarter, week, day of the year, a fourth section) | the default format | |
| A time of day (a column whose dates are all 1899-12-30) | a fraction of a day, shown as a time | it was shown as a day of 1899 |
| A fraction of a second (`23:59:59.500`) | kept in the serial number; the CSV writes `2024-01-31 23:59:59.500`, to the millisecond, or to the microsecond where there is more | it was cut to the second in the data of every visual (G532, 2027-01-01), which also merged two moments of one second and made a click on one filter by none. What Desktop's CSV writes was not observed |
| A date before 1900-03-01 | text, `1850-07-04 06:30:00` | Excel has no day before 1900 and counts a 29 February 1900; openpyxl read 1 January 1900 as 2 January |
| A whole number of more than 15 significant digits | text, every digit | a cell's number is a double: LibreOffice showed `9.007199254741E+015` |
| A measure that gives a date | a date | it was text, as the measure's column has no type |
| A text such as `_x0041_` | `_x005F_x0041_` | it stands for `A` in a workbook: LibreOffice read it so. openpyxl gives it back as written |
| A text of more than 32,767 characters | its beginning and `…`, with a warning | a cell's limit |
| A text that starts with `=` | the text | a string cell is never run |

Columns are as wide as what they show, 60 characters at most: dates were `###` in LibreOffice. A matrix
in its current layout has its columns in the matrix's order (they came as the rows met them), its
column labels in their formats, and at most a worksheet's 16,384 columns, with a warning.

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
