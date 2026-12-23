# Editing a model in bulk

Many model changes touch dozens or thousands of objects at once. BIcraft does them as single,
validated edits, each one undo step:

- **Find and replace in DAX** (`model.replace_dax`; the Modeling tab's Find and replace in DAX):
  a text or a regular expression with groups, case and whole-word options, across measures,
  calculated columns and tables, and on request calculation items, KPI expressions, DAX
  functions, dynamic format strings and row filters, narrowed by table, display folder or name.
  The preview shows each expression before and after with the matches highlighted; every new
  expression is checked by the DAX binder before anything is written.
- **Measures from a template** (`measure.from_template`; Measures from a template, or the Model
  explorer's menu on selected measures): one measure per base measure from a DAX template with
  `{measure}`, `{table}` and `{date}`, a name pattern, target table, display folder and format
  string; ready templates for year to date, month to date, previous year and year-over-year
  change; names already taken are refused or skipped.
- **Translations in a spreadsheet** (`translations.export`, `translations.import`; the Modeling
  tab's Export translations and Import translations): every caption, description and display
  folder with the model's text and one column per culture, to CSV or XLSX (all rows or only the
  missing ones); the translator's file comes back with a preview of what changes, the cultures
  added, the rows whose object is gone or whose text changed, in one undo step. Nothing is
  machine-translated.
- **Value styles** (`column.set_value_styles`, `model.apply_value_styles`; a column's menu and
  the Modeling tab's Value styles): colour, icon and image rules kept on a column (a value or a list, starts with,
  contains, number and date ranges, blanks, a fallback) that every visual showing the column
  uses, written as Power BI's own per-value colours, Field value cell formats, table-cell icons and Image URL measures, so the report
  stays consistent in BIcraft and in Power BI Desktop. The author's colours are kept unless asked.
- **The same properties on many objects** (`model.set_properties`, the Properties pane with
  several tables, columns or measures selected, up to 10,000): description, hidden, display
  folder, format, data category, summarization, sort by column, synonyms, storage mode.
- **Renames that follow through**: renaming a table, column or measure rewrites the DAX that uses
  it, and with `update_report` the report too.
- **Atomic batches** (`batch` over MCP and `bicraft-cli`): any list of commands, all or nothing,
  one undo step; a step can use a value an earlier step answered (`{"$ref": "0.visual"}`).
- **Model-wide structures**: calculation groups, perspectives and translations, each edited as a
  whole (`calculation_group.*`, `perspective.set`, `translation.set`).
- **Rules and clean-up**: best-practice rules and model and report checks over the whole file
  (`model.analyze`), re-run after each edit in the app's Problems pane, and what nothing uses
  listed and removed in one edit (`model.unused`, `model.remove_unused`).
- **Model documentation**: a data dictionary of tables, columns, measures, relationships, roles,
  calculation groups, perspectives and translations, with where each object is used, as Markdown,
  one searchable HTML file or an Excel workbook (`model.document`).
- **Scripts**: the TMDL view scripts any set of objects (`tmdl.script`), to edit as text and apply
  back in one step (`tmdl.apply`); `dax.format` lays out a DAX expression or query.
