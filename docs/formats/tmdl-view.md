# TMDL view and TMDL scripts

Sources: Microsoft Learn, [Work with TMDL view in Power BI Desktop](https://learn.microsoft.com/en-us/power-bi/transform-model/desktop-tmdl-view)
(script objects from the Data pane or the Model explorer, script tabs, Apply, the success and
failure notifications, scripts saved with a PBIP project) and [TMDL scripts](https://learn.microsoft.com/en-us/analysis-services/tmdl/tmdl-scripts)
(`createOrReplace`, `ref`, one command per script), and "Power BI Desktop project semantic model
folder" (the `TMDLScripts` folder, below). The TMDL syntax itself is in
[tmdl.md](tmdl.md). Nothing here was compared with a script Desktop wrote.

## Script

A script is one command and the objects under it, indented one tab:

```
createOrReplace

	ref table Sales

		measure Total = SUM(Sales[Amount])
			formatString: 0

	function Half = (x : NUMERIC) => x / 2
```

- `tmdl.script {objects?}` scripts model objects (`model`, `table`, `column`, `measure`,
  `hierarchy`, `partition`, `function`, `expression`, `relationship`, `role`, `perspective`,
  `culture`; members name their `table`). A table is scripted whole; a member is scripted under
  `ref table T`, consecutive members of one table under one `ref table`. Without objects, the
  whole model (database and model first). Output uses LF line endings.
- Learn: scripting fills the tab shown when it is empty, else opens a new tab. Scripts can also be
  copied (BIcraft's Copy button puts the tab's text on the clipboard).

## Apply (createOrReplace)

`tmdl.apply {script, force?}`:

- Each object the script declares is created, or replaces the model's object of that kind and
  name **with all its descendants** (a scripted table without one of its measures loses it).
  Object order does not matter.
- `ref table T` declares nothing itself: its child columns, measures, hierarchies and partitions
  replace or add T's; an unknown T is an error.
- `database` or `model` replaces the whole model.
- Everything that cannot be applied is told, each at its line, not the first alone (a script that does not parse stops at the
  parse error).
- The script is parsed, merged into a copy of the model, and the DAX of every object it touched is
  validated (measures, calculated columns and tables, functions, row filters) before anything
  changes; a parse error, an unknown `ref`, an object kind it cannot apply, or invalid DAX
  (unless `force`, which keeps it with warnings) changes nothing. Errors read `line L, column
  C: message`, positions in the script.
- A script that would leave a relationship, a sort-by column, a hierarchy level or a role
  without its table or column, or two objects of one name (ignoring case), changes nothing either,
  `force` or not; what the model already lacked before the script is not held against it.
- A successful Apply is one undo step and answers `{applied: [{kind, name, table?, action:
  added|replaced|renamed, from?}], removed?: [{kind, name, table?}], warnings}`; `removed` lists
  what a replaced parent no longer has.

### Compatibility level

Learn: when a change needs a higher compatibility level, the TMDL view says which objects need it
and asks whether to upgrade. `tmdl.apply {upgrade?}` raises the level in the script's own undo
step and says so in `warnings`; with `upgrade: false` it refuses, naming the objects and the
line of the first. The view applies with `upgrade: false`, then asks (**Upgrade and apply**,
Cancel). `tmdl.check` answers `compatibility: {current, required, objects: [{object, level,
line, column}]}`.

The levels (`crates/tmdl/src/levels.rs`) are those the public Tabular Object Model reference
gives in the remarks of each class or property ("only supported when the compatibility level of
the database is at N or above"), read on 2026-12-23:

| Object | Level | Object | Level |
|---|---|---|---|
| `function` | 1702 | `changedProperty` | 1567 |
| `calendar` | 1701 | `disableAutoExists` | 1566 |
| `bindingInfo` | 1608 | `queryGroup` | 1480 |
| `valueFilterBehavior` | 1606 | `calculationGroup` | 1470 |
| `noSelectionExpression`, `multipleOrEmptySelectionExpression` | 1605 | `alternateOf` | 1460 |
| `dataCoverageDefinition` | 1603 | `refreshPolicy` | 1450 |
| `formatStringDefinition` of a measure | 1601 | `detailRowsDefinition`, `defaultDetailRowsDefinition` | 1400 |

Lineage tags (1540) are not in the table: BIcraft writes them at every level.

### Nested objects under `ref`

A `ref` names an object of the model and leaves it as it is; the objects indented under it are applied alone: each
replaces the one of its kind and name, or is added (BIcraft's reading of the `ref` keyword of TMDL scripts, which marks an
object the script refers to without declaring it). An object under a `ref` may be a `ref` itself, at any depth.

| Under | Applied alone |
|---|---|
| any of these, and `ref model Model`, `ref relationship`, `ref expression`, `ref function`, `ref dataSource`, `ref queryGroup`, `ref variation`, `ref calendar`, `ref kpi` | `annotation`, `extendedProperty`, `changedProperty` |
| `ref table T` | `column`, `measure`, `hierarchy`, `partition`, `calculationGroup`, `refreshPolicy`, `defaultDetailRowsDefinition`, `calendar` |
| `ref measure M` | `kpi`, `formatStringDefinition`, `detailRowsDefinition` |
| `ref column C` | `variation`, `alternateOf`, `relatedColumnDetails` |
| `ref hierarchy H` | `level` (its ordinal kept) |
| `ref partition P` | `dataCoverageDefinition` |
| `ref calculationGroup` | `calculationItem` (its ordinal kept, or the next one), `noSelectionExpression`, `multipleOrEmptySelectionExpression` |
| `ref calculationItem I` | `formatStringDefinition` |
| `ref role R`, `ref tablePermission T` in it | `tablePermission`, `member`; `columnPermission` |
| `ref perspective P`, `ref perspectiveTable T` in it | `perspectiveTable`; `perspectiveColumn`, `perspectiveMeasure`, `perspectiveHierarchy` |
| `ref cultureInfo C` | `linguisticMetadata` |

The DAX they bring is validated, and what they name must be in the model once the whole script is merged: the column of a
level, the table of a permission, what a perspective shows. A property line under a `ref`, any other object there, and a
`ref` to an object the model does not have are errors at their lines. A `calculationGroup` under `ref table T` without `ref`
replaces T's whole group (its items included). A `ref` with nothing under it only fixes an order.

### Renames

An object of the script whose `lineageTag` is that of a model object of the same kind with
another name (a table; a measure or column of the same table; a function; a shared expression)
is a rename: Apply renames the model object first through `table.rename`, `measure.rename`,
`column.rename` (DAX, relationships and the report's bindings follow), `function.rename` or
`expression.rename`, then applies the script, all in one undo step; if the script then fails,
the renames are rolled back too. The applied entry reads `action: renamed, from: <old name>`.
Without a lineage tag no rename is detected: the object is added and the old one stays. This
follows the lineage tag's role of identifying an object across renames ([tmdl.md](tmdl.md));
how Desktop's TMDL view detects renames was not observed.

## Check and Preview

`tmdl.check {script}` (read-only, the TMDL view's **Preview** and its Problems pane, the
Analyze ribbon's Preview TMDL script) runs what Apply would do on a copy of the model and answers
`{problems: [{severity: error|warning, line, column, message, object?}], applies, changes:
[{kind, name, table?, action, from?, before?, after?, unchanged?}], notes, compatibility?}`:

- `problems`: the parse error, an unknown `ref` or an object it cannot apply (one error at its
  line), else every DAX diagnostic of the objects the script touches, at their lines in the
  script; `applies` is false when Apply would refuse.
- `changes`: what Apply would add, replace, rename or remove (`unchanged` for an object replaced
  by the same definition; the members of a removed table are not listed apart), each with the object's TMDL before
  (`before`, absent for an added object) and after (`after`), as `tmdl.script` writes them;
  the first 500 changes carry their text, each text capped at 256 KiB.

The session is not changed. This is BIcraft's preview: Desktop's Preview diff layout was not
compared.

## Format

`tmdl.format {script}` (read-only, the TMDL view's **Format**, the Model ribbon's Format TMDL script)
lays a script out anew with BIcraft's TMDL writer: the script is read as Apply reads it, and each
object it declares is written back as `tmdl.script` writes it (tabs, one blank line between
objects, the writer's order of properties; members under one `ref table`). A script with a
`database` or `model` entry is written as Script model writes the whole model. The result is
read again and must declare the same objects with the same definitions, else nothing changes and
an error says so; a script that does not parse gets the `line L, column C` error Apply gives.
Formatting a formatted script changes nothing. Answers `{script, changed}`. Desktop's own
Format layout was not compared; this is BIcraft's writer's layout.

## UI

The TMDL view (its status bar icon; the palette's Script TMDL; the Model ribbon's TMDL group, shown with the view: Apply, Format
and Preview TMDL script) has script tabs along the bottom (new, rename, duplicate, close), the editor, **Apply**
(Ctrl+Enter), **Script model**, **Copy** and **Format** (a text typed while it runs wins).
Script TMDL is on the Data pane's table and field menus and on the Model explorer's model,
table, measure and function menus. A failed Apply shows Error with the message and Go to line L,
column C, which puts the editor's cursor there.

The editor colours the script with the theme's syntax tokens (`crates/ui/src/tmdl_text.rs`):
commands and object keywords as keywords, property names, string, number and boolean values,
comments, and expressions (after `=`, on the line or indented below it, or between ```` ``` ````
fences) as DAX. Half a second after the text stops changing the view runs `tmdl.check`: the
first error is underlined in the editor and the tool bar's **Problems (n)** opens the Problems
pane (each problem's severity with an icon and a word, line, column and message; a click puts
the cursor there). **Preview** opens the pane on the changes, their count first: per object a title (Added,
Replaced, Renamed, with the old name, Removed, Unchanged) and its lines before and after, kept lines dimmed, removed
lines prefixed `-` and struck through, added lines prefixed `+`.

## Script tabs in a project

Sources: Microsoft Learn, "Power BI Desktop project semantic model folder"
(`learn.microsoft.com/power-bi/developer/projects/projects-dataset`, page dated 2026-09-23,
sections "TMDLScripts\ folder" and ".pbi\tmdlscripts.json").

| Path (relative to `<Name>.SemanticModel/`) | Content | Label |
|---|---|---|
| `TMDLScripts/<tab name>.tmdl` | one file per script tab of the TMDL view, the tab's text | Documented (Learn) |
| `TMDLScripts/.pbi/tmdlscripts.json` | the view's settings, such as the tab order and the tab shown | Documented (Learn); shape assumed |

Learn names the file's settings (default tab, tab order) but no file Desktop wrote was read, so
BIcraft writes and reads it with the shape Desktop gives `daxQueries.json`
([dax-queries.md](dax-queries.md)): `{"version": "1.0.0", "tabOrder": [...], "defaultTab":
"..."}`. The reading and writing rules are those of the DAX query tabs (`crates/pbip/src/
dax_queries.rs`): tab names are file names, valid on Windows and Linux and unique ignoring case;
`file.open` reads the `.tmdl` files directly in the folder; `file.save` writes the tabs only
after they changed, removing the files of closed tabs. A project without a semantic model, a report over a published
one, has no place for them: they are kept for the session, and the save says so.

`tmdl.scripts {}` (read-only) lists the tabs (`{tabs: [{name, text}], default_tab, saved_in,
dirty, generation, error}`, also the snapshot's `tmdl_scripts`); `tmdl.set_scripts {tabs:
[{name, text?}], default_tab?}` replaces them, an unsaved change of its own (`dirty.queries`, no
undo step) that `file.save` writes into a PBIP project and `file.save_as` / `project.new` into the
new one; a PBIX, PBIT or model.bim keeps them for the session. The TMDL view sends its tabs with
`tmdl.set_scripts` after a pause in typing and before every save, and shows the project's tabs
after `file.open`.

Not done: a comparison with Desktop's Preview and Problems pane, and a `tmdlscripts.json` read from a project
Desktop saved ([docs/gaps.md](../gaps.md)).
