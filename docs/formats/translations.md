# Translations: cultures, translated captions and the translation spreadsheet (M10.4, G150)

Sources: Microsoft Learn, "Cultures object (TMSL)" and the TMSL / TMDL schema of `cultures`
(`name`, `translations`, `linguisticMetadata`); [MS-SSAS-T] `Culture`, `ObjectTranslation` and
`LinguisticMetadata` rows (see [metadata-sqlitedb.md](metadata-sqlitedb.md)); the TMDL folder
layout BIcraft reads and writes ([tmdl.md](tmdl.md)). The spreadsheet layout at the end is
BIcraft's own; Power BI has no file of this kind.

## What a culture holds

A model's `cultures[]` entry has a `name` (a culture name such as `fr-FR`) and two independent
parts:

| Part | What it is | Stored as | BIcraft |
|---|---|---|---|
| `translations` | translated captions, descriptions and display folders of model objects | TMSL `translations.model {name, translatedCaption?, translatedDescription?, tables: [{name, …, columns, measures, hierarchies: [{…, levels}]}], perspectives, roles, expressions}`; TMDL `cultures/<name>.tmdl` with `translations` blocks; PBIX `ObjectTranslation` rows (`Property` 1 caption, 2 description, 3 displayFolder) | edited by `translation.set` and `translations.import`, read by `translation.list` and `translations.export` |
| `linguisticMetadata` | the Q&A linguistic schema of that language (`content`, `contentType` json or xml) | TMSL `linguisticMetadata`; TMDL `linguisticMetadata` in the same file; PBIX `LinguisticMetadata` row | kept as it is by every translation command; only synonyms edit it ([model-objects.md](model-objects.md)) |

Desktop writes a culture with only `linguisticMetadata` for the model's own language (its Q&A
schema): that culture has no `translations` and is not a translation. A translation culture
usually has `translations` only. Both may be on one entry; neither depends on the other.

`translatedDisplayFolder` exists on columns, measures and hierarchies only. Entries name their
objects, so renames rewrite them (`metadata_updated`) and removals drop them
(`translations_dropped`); BIcraft keeps entries in model order and drops entries that translate
nothing, as the TMDL and metadata readers return them, so TMDL, TMSL and PBIX round trips give
back the same tree.

## The translation spreadsheet (BIcraft's own layout)

`translations.export` writes, and `translations.import` reads, one sheet:

| Column | Holds |
|---|---|
| `Kind` | `model`, `table`, `column`, `measure`, `hierarchy`, `level`, `perspective`; `role` and `expression` only when a culture translates one |
| `Object` | the full name: the model's, a table's, a perspective's, a role's or an expression's name; `'Table'[Name]` for a column, a measure or a hierarchy; `'Table'[Hierarchy].[Level]` for a level (`'` and `]` doubled as in DAX; `Table[Name]` and `[Measure]` are read too) |
| `Property` | `caption`, `description` or `display_folder` |
| `Default` | the model's own text: the name for a caption, the description, the display folder |
| one per culture | the translation, empty when there is none |

Rows are in model order; every object has a caption row, description and display-folder rows only
where the object has one or a culture translates it. Hidden objects are included; the internal
row-number column is not.

- **CSV**: UTF-8 with a byte order mark, CRLF lines, RFC 4180 quoting (commas, quotes and line
  breaks inside a quoted field). Read back with any of `,`, `;` or tab as the delimiter (the same
  detection as the CSV reader), so a file a spreadsheet saved with semicolons reads too.
- **Formula guard (CSV)**: a cell whose text starts with `=`, `+`, `-` or `@` after any number of
  `'` is written with one more `'` in front (`=1+1` → `'=1+1`, `'@x` → `''@x`), so a spreadsheet
  does not run it as a formula; the import takes exactly one `'` off such a cell, so every text
  comes back as it was. Other texts, `'s-Hertogenbosch` included, are written as they are.
- **XLSX**: one sheet of inline strings (no formulas), the header row bold, written with the same
  minimal SpreadsheetML writer as Export data; the import reads the workbook's first sheet. A text
  longer than a cell holds (32,767 UTF-16 units) is cut there: the export says so in `warnings`, and
  the import leaves the whole text where the cell still holds what the export cut.

Import rules:

- rows match by `Kind` and `Object`, without regard to case, as names do; a row whose object is
  not in the model is reported (`unknown`), not applied;
- a non-empty culture cell sets that translation; an empty cell changes nothing (removing a
  translation stays `translation.set {value: null}`); nothing is translated by the program;
- a culture column the model lacks is added when it holds a translation; its name must be
  well formed: a culture BIcraft's locale tables list (`bicraft_locale`, [locales.md](locales.md))
  takes their spelling (`de-de` → `de-DE`), another region of a known language is kept as written; a
  language the tables lack is added when it names its region (`cy-GB`, `uz-Latn-UZ`), with a
  warning to check its spelling, and refuses the file otherwise;
  a header that is not a culture name (`Notes`) is ignored and listed;
- a `Default` that differs from the model's text is reported as `stale` (the source text changed
  since the export) and still applied;
- a display folder on an object that has none, an unknown kind or property, a text over 32,768
  characters are reported as `invalid`; a cell set twice is reported in `duplicates` (the last
  wins);
- every change is one edit: one undo step, nothing written when the preview is asked for.

Power BI Desktop 2.161.851.0 (Store edition, French UI), 2026-12-22: a PBIX whose
translations came back from an edited CSV, a new `de-DE` culture included, opened with no message;
the file Desktop saved held every translation and the added culture.
