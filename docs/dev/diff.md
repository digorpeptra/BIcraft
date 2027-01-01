# Compare and merge: how

How to use `bicraft-cli diff` and `merge`, their options, and how to set Git up: [compare and merge reports](../diff.md). What this page was before: [the history](../history/diff.md).

Both read their files into the format-neutral model and report (`bicraft-model`, `bicraft-report`) and compare objects there, so a PBIX is compared with a project, or TMDL with TMSL.

| Part | Where |
|---|---|
| the comparison, the three-way merge of JSON | crate `bicraft-diff` |
| the three-way merge of TMDL | `crates/tmdl/src/merge.rs` |
| commands `file.diff`, `file.textconv`, `file.merge` | `crates/engine/src/diff.rs`, `merge.rs`, `merge_project.rs`, `merge_check.rs` |
| what runs git | `apps/bicraft-cli/src/diff_cmd.rs`, `merge_cmd.rs` |

`file.diff` only reads, so a reader may run it. `a` or `b` may be `null`, for a file added or deleted. On a server the paths stay in the workspace ([server-mode.md](server-mode.md#path-rules)).

## What is compared

**Model**

- Tables: description, hidden, annotations, other properties.
- Columns: data type, expression, source column, format string, display folder, summarize-by,
  sort-by column, data category, description, hidden. Row-number columns are skipped.
- Measures: expression, format string, display folder, description, hidden.
- Partitions and M queries: mode, source type, expression.
- Hierarchies, calculation groups and their items.
- Relationships: endpoints, active flag, cross-filter direction, cardinalities.
- Roles: model permission, the RLS filter of each table, members.
- Perspectives, cultures (translations, linguistic metadata), data sources, shared
  expressions, and parameters (an M expression with `IsParameterQuery=true`).
- Model properties: culture, compatibility level, annotations, and the other properties.

**Report**

- Pages: display name, size, display option, visibility, formatting, filters.
- Visuals: type, position and size, z-order and tab order, group, hidden flag, the fields
  bound to each role (added, removed, reordered) with what the visual says of each (its name
  there, "Show value as", its format, the expression of a visual calculation), "Show items with no
  data", filters, sorting and other query properties, and formatting.
- Report-level: page order, filters, theme, settings and other properties, formatting.
- Bookmarks.
- Static resources. A JSON resource such as a custom theme is compared property by property.

**Data.** Two PBIX files also compare their `DataModel` parts by the size and CRC-32 stored
in the ZIP directory, without decompressing them. The `DataModel` holds the metadata too, so
a changed stamp is listed as a change only when the metadata is the same, which means a
refresh. The JSON always carries `data: {a, b, same}` for two PBIX files.

## Identity, renames and moves

Objects are matched in four steps. Each step only looks at what is still unmatched:

1. Same name.
2. Same lineage tag.
3. Same name ignoring case.
4. Same content. Content means a measure's DAX after normalisation, a column's source column
   or expression plus its type, a table's column names plus its M source, a relationship's
   endpoints, a visual's type, fields and position, a page's display name, or a filter's field.

A tag or content match counts only when it is unique on both sides. A pair matched after step
1 is reported as `renamed`, with `from` (the old id) and `how` (`lineage_tag`, `case`,
`content`).

Measures are unique in a model, so a measure found in another table is reported as `moved`. A
visual found on another page is also `moved`.

Relationships get generated names, so a different name alone is never reported. A renamed
table or column does not make its relationships look changed: `a`'s endpoints are translated
to `b`'s names first.

Pages are matched by id, then by display name. A regenerated page folder is therefore not a
change. Visuals are matched by id, then by content within the page, then by id across pages.

## Noise that is never reported

- `$schema` URLs, `version.json`, and `reportVersionAtImport`.
- The `PBIDesktopVersion` and `PBI_ProTooling` annotations.
- Timestamps: `modifiedTime`, `structureModifiedTime`, `refreshedTime`, `lastUpdate`,
  `lastSchemaUpdate`, `lastProcessed`, `createdTimestamp`.
- The database name and id.
- The active page, and the drill level a visual opens on (`active`).
- Lineage tags, which pair objects, and the names made for a field in a visual's query
  (`queryRef`, `nativeQueryRef`).
- The size of a page of the old dynamic kind: PBIR holds none.
- The order of tables, columns, measures, relationships, roles, pages, visuals, filters and
  named JSON arrays.
- Generated partition and relationship names.
- CRLF against LF.
- `summarizeBy: default` against no value.
- Properties only a legacy layout can hold (PBIR has no place for them), when the other side
  is PBIR. Between two legacy reports they are compared.
- An empty theme collection against none.

DAX changes that only touch whitespace, comments, quoting (`'Sales'` against `Sales`) or the
case of names and keywords are reported with `cosmetic: true`. M changes that only touch
whitespace or comments are reported the same way. `--ignore-whitespace` drops both.

## Output

The JSON form:

<!-- output of: bicraft-cli diff old.pbix new.pbix --json -->
```json
{
  "a": {"path": "old.pbix", "kind": "pbix", "report_format": "legacy"},
  "b": {"path": "new/Sales.pbip", "kind": "pbip", "report_format": "pbir"},
  "identical": false,
  "summary": {"added": 1, "removed": 0, "changed": 2, "renamed": 1, "moved": 0},
  "changes": [
    {"area": "model", "object": "measure", "id": "measure 'Sales'[Total]", "change": "changed",
     "properties": [{"property": "expression", "before": "SUM(Sales[Amount])",
                     "after": "SUMX(Sales, Sales[Qty] * Sales[Price])"}]},
    {"area": "model", "object": "measure", "id": "measure 'Sales'[Revenue]", "change": "renamed",
     "from": "measure 'Sales'[Sales Amount]", "how": "lineage_tag"},
    {"area": "report", "object": "visual", "id": "visual 3f2a on page \"Overview\"",
     "change": "changed", "label": "clusteredColumnChart (Sales[Total], Date[Year])",
     "properties": [{"property": "position", "before": "10,20 300x200", "after": "10,40 300x200"}],
     "fields": [{"role": "Y", "added": ["Sales[Margin]"]}],
     "formatting": [{"property": "legend.show", "before": "true", "after": "false"}]}
  ]
}
```

- `before` and `after` on a change summarise a removed or an added object.
- On a property, a missing `before` means the property was added, and a missing `after`
  means it was removed.
- `notes` lists what was not compared. For example, when one side's report cannot be read,
  reports are not compared at all. With `--report-only` (`scope: "report"`) an unreadable
  report is an error instead.
- Changes are sorted by area, then section (tables with their members, relationships, roles,
  …; pages with their visuals), then id. Only byte comparisons are used, so the JSON, text and
  Markdown are byte-identical on Windows and Linux.
- A change of an expression that is only layout has `cosmetic: true`; the text form writes `whitespace, comments or case only`.

The Markdown form has a summary table, one bullet per change, and a `diff` code block for
each expression. Its fences are longer than any backtick run in the content.

## Git

`bicraft-cli diff` with git's seven arguments of an external diff (`path old-file old-hex old-mode new-file new-hex new-mode`) shows an added or deleted file as everything added or removed, and exits 0
on differences, so that `git diff` goes on to the next file. A file whose extension git dropped is still recognised as a package by its ZIP signature.

`bicraft-cli diff --textconv FILE` (`file.textconv`) is the other way, a line diff: a canonical text of one file, objects sorted by name, one property a line, expressions as indented blocks, noise left
out. Set it with `git config diff.bicraft.textconv "bicraft-cli diff --textconv"`; when both are set, `command` wins.

`--git REV1 [REV2] PATH` reads the repository and nothing else: `git rev-parse`, `git cat-file -t`, `git ls-tree` and `git cat-file --batch`, with `GIT_OPTIONAL_LOCKS=0`. `PATH` is a `.pbip` with its
`.SemanticModel` and `.Report` folders, a project folder, or a `.pbix`, `.pbit` or `.bim`. Blobs are streamed into a temporary folder that is removed afterwards; `.pbi/` is never copied. Revisions that
start with `-` are refused; unsafe names, links and submodules are refused or skipped; a revision holds 100,000 files and 8 GiB at most.

Whatever runs git exists in the CLI only: no engine command spawns git, so MCP and HTTP cannot reach it.

## Merging branches

One file, as git's merge driver, or a whole project. For one file the format comes from its name, which `--path NAME` gives when the files are temporary copies.

The driver writes the result into `%A` and lists the conflicts on stderr. When it cannot merge a file by object (another kind of file, a version that does not read), it merges it line by line with
`git merge-file` and says so: git always gets a result. `merge.bicraft.recursive` is `binary`, which takes one of several common ancestors, where the driver could leave markers inside the base.

### What is merged by object

- **TMDL** (`.tmdl`): every entry of the file is matched by kind and name, then by `lineageTag`
  among the unmatched ones. Entries are tables, columns, measures, hierarchies and their levels,
  partitions, relationships, roles and their table permissions, perspectives, cultures,
  annotations, expressions, and `ref` lines. Each entry's expression, description, name and
  properties merge one by one. The linguistic metadata of a culture merges as the JSON it is.
- **TMSL** (`model.bim`) **and PBIR JSON** (`report.json`, `pages.json`, `page.json`,
  `visual.json`, `mobile.json`, bookmarks, `reportExtensions.json`), **and the project's other JSON
  files** (`definition.pbir`, `definition.pbism`, `.pbip`, `.platform`, `diagramLayout.json`,
  themes): objects merge key by key. Arrays merge item by item where their items have an
  identity:

  | Items | Known by |
  |---|---|
  | tables, columns, measures, partitions, relationships, roles, annotations, filters, bookmarks, … | `name`, then `lineageTag` |
  | the fields of a visual (`projections`; under their role in a legacy report) | `queryRef` |
  | the entries of a formatting object | `selector` (none: the entry for all) |
  | visual interactions | their source and target |
  | the tables of a model diagram | `nodeIndex` |
  | the visuals of a legacy `report.json` | the `name` in their `config` |
  | `pageOrder`, a bookmark group's `children` | the name itself |

  Other arrays of objects with the same length on all three sides merge index by index. Any other
  array is one value.
- **Legacy `report.json`**: the JSON held in text (`config`, `filters`) merges as JSON, so one
  person can move a visual while another formats it.
- An expression (`expr`, a DAX or M text), a field and a filter are each one value: half of each
  side's would be neither's.

The rules, for each value:

| Base → ours | Base → theirs | Result |
|---|---|---|
| unchanged | changed | theirs |
| changed | unchanged | ours |
| changed | changed the same way | that value |
| changed | changed another way | conflict |
| unchanged | deleted | deleted |
| changed | deleted (or the reverse) | conflict |
| (absent) | added | added; added on both sides under one name, the two merge with no base |

- A rename recognised by `lineageTag` on one side and an edit on the other both apply. DAX that
  refers to the old name is not rewritten: in a project, the check names it.
- Order changes alone are not changes. Objects come in ours' order, and an object theirs added
  follows the object it follows in theirs. Where both sides added objects at one place, the names
  decide which come first, so that both ways round give the same list.
- The order of report pages, of a visual's fields, of bookmarks, of the editor's queries
  (`PBI_QueryOrder`), of hierarchy levels and of calculation items says something, and merges as a
  value does: the side that changed it gives it. Two different orders are a conflict (`order`).
  Levels and calculation items are numbered again when both sides added some.
- Everything theirs did not change keeps ours' text byte for byte in TMDL. A JSON file whose merge
  differs from ours is laid out again with ours' indentation, line endings and final newline; its
  numbers and strings keep the characters their version wrote. When either side is unchanged,
  the other side's file is the result as it is.
- What says nothing is never a conflict. Of two format versions (`$schema`, the `version` of a
  project file, the compatibility level) the higher is kept. Ours' value is kept for timestamps, the
  `PBIDesktopVersion` and `PBI_ProTooling` annotations, the page a report opens on, a diagram's zoom
  and scroll position, the `lineageTag` of one object both sides added, and the name of one
  relationship (the same two columns) both sides added.

### Merging a project

With three projects, every file of the model and the report is merged as above (`.pbi/`, one
machine's settings and data, is left alone), and what one file does not show is followed:

- A renamed table takes its file with it: what the other side changed in the table goes to the file
  under its new name.
- A page or a visual is one object. Deleted on one side and changed in any of its files on the
  other, it is one conflict, and it stays or goes whole. The page order lists exactly the pages that
  are left, and the page the report opens on is one of them.
- A table a conflict keeps stays in the model's list (`ref table`).
- A picture, or another file that is not text by object, changed on both sides is one conflict
  (`file`); ours' is kept.

Nothing is written before the whole project is merged. `-o` with ours' folder merges in place:
every change is made or none, as by a save ([recovery.md](recovery.md#saves-that-are-cut-short)), and files
the merge leaves out are removed. When another program changed one of these files since the merge read it,
nothing is written: merge again. A merge that would not read is never written over ours, and a file that is of
none of the three projects is never replaced. The three versions must keep the model in one format (TMDL or `model.bim`) and the
report in one format (PBIR or `report.json`); convert one first otherwise.

### Names one side changed

Before the files are merged, what one side renamed (a table, a column, a measure, a query) or moved (a measure, to
another table) is done in the base and in the other side too, by the commands that rename and move
(`crates/engine/src/merge_names.rs`): their formulas, fields, filters and queries then say the new name, and a value both
wrote with it is the same value. An object is known by its lineage tag. The commands run on the versions read whole;
what they change in the documents is merged into the files by object, so that everything else stays as it was
written. A table the measure moves into, which only one side has, is given to the others, without its measures. Left
alone: a name both sides changed, one the other side has taken, one that waits for another in a circle (`A` to `B` and `B`
to `A`), and all of them when a version does not read. The answer's `followed` lists them: `[{from, to, by}]`.

One `.tmdl` file merged alone, as git's driver does, does not know the other files: its names are not followed.

### Merging a package

Three `.pbix` or `.pbit` are put in projects in a temporary folder and merged as those are
(`crates/engine/src/merge_package.rs`). The result is saved into ours, so it keeps the rows ours has; a table whose
source does not run here is written without rows, and a warning says so. With conflicts, a package is written only with
`on_conflict` ours or theirs; `not_written` says why it was not. `out` may also be a folder, for a project. git's copies of
the versions have no extension: `path` gives it.

### What is checked

Two changes that touch nothing in common can still break each other: a measure that reads a
column the other side deleted, or one under a name both sides changed. The merged
project (with ours' value in each conflict, or theirs' with `--on-conflict theirs`) is read, and the
checks of `model.validate`, `model.analyze` (the model's own rules) and `report.validate` run on
it: DAX and M, relationships and their columns, sort-by columns, hierarchy levels, row filters,
names used twice, two active relationships between two tables, the fields of visuals, filters and
bookmarks, visual interactions. A problem that ours or theirs had already is left out. The
others are the answer's `problems`; an error among them makes the merge not clean:

```text
bicraft: ERROR after the merge: measure `Twice` of table `Sales`: `[Total]` is not a measure or a column of any table
    ours renamed measure 'Sales'[Total] to measure 'Sales'[Revenue]
bicraft: ERROR after the merge: measure `Margin` of table `Sales`: table `Sales` has no column or measure `Cost`
```

A single `model.bim` holds the whole model, so it is checked as well, also by the merge driver.

### Conflicts

Each conflict is reported with the object's path, the property, and the base, ours and theirs
values (`file` too, for a project). The report goes to `--report FILE` (JSON), to the answer's
`conflicts`, and to stderr:

```text
bicraft: CONFLICT (by object) in definition/tables/Sales.tmdl: table Sales / measure Total: expression
    ours:   SUM(Sales[Amount]) * 2
    theirs: SUM(Sales[Amount]) + 1
```

The written file holds both versions between git's usual conflict markers, around the lines of that
one value only; the rest of the file is merged:

    table Sales
    	lineageTag: …

    <<<<<<< ours
    	measure Total = SUM(Sales[Amount]) * 2
    =======
    	measure Total = SUM(Sales[Amount]) + 1
    >>>>>>> theirs
    		formatString: 0

A JSON file is marked the same way:

    "position": {
    <<<<<<< ours
      "x": 110,
    =======
      "x": 40,
    >>>>>>> theirs
      "y": 20,

Ours' part of every conflict, or theirs', leaves a file that reads, commas included. An object one side deleted is there between the markers on one side
and absent on the other. A file, a page or a visual that one side deleted and the other changed
has no lines to mark: the changed version is left in the tree, as git leaves it, and the conflict is
in the report. A conflict inside a legacy report's `config` marks its whole line.

Over MCP, `file.merge` takes `{base, ours, theirs, path?, out?, report?, on_conflict?}`. Without
`out`, the answer carries the merged `text` of one file, or what would change in a project, and nothing
is written, so a reader may run it. In server mode every path follows the workspace sandbox, and a
project may hold no link.

### Limits

Those a user meets are in [compare and merge reports](../diff.md#limits). Beyond them:

- A page or visual folder renamed by hand is not followed: deleted on one side, changed on the other.
- Both versions of a `.tmdl` file are expected to use the same indentation (Desktop writes
  tabs). A merge that would not read back is refused, and the driver then merges the file line
  by line.
- Each version of a file is at most 64 MiB, a project at most 100,000 files and 2 GiB. Past 64
  levels of JSON nesting, values are compared whole.

## Bounded work on hostile input

- **Metadata only.** A PBIX is opened with its `DataModel` left in the file. Only
  `metadata.sqlitedb` is decompressed, as a stream. A PBIP's `.pbi/cache.abf` is never read.
- **Generic JSON comparisons** (the properties formats keep that bicraft does not model):
  - at most 48 levels deep;
  - at most 100 properties per object, then a `…` entry counting the rest;
  - values over 4 KiB are summarised.
- **Changes.** At most 20,000 changes, then a note.
- **Expressions.** Normalisation runs only up to 4 MiB. Longer expressions are compared as
  text.
- **Line diffs** (Myers):
  - the common prefix and suffix are stripped first;
  - at most 50,000 lines a side and 1,000 edits;
  - past either limit, the middle is shown as removed then added;
  - the backtracking trace is O(edits²).
  The text and Markdown forms show at most 400 lines per block and 30 formatting entries per
  object.
- **Tests.** The crate tests cover deep JSON, a 1 MB expression, thousands of objects, and
  duplicate and empty names. The engine tests cover empty, truncated and corrupted packages.
