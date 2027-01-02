# PBIR: the enhanced report format (`definition/`)

Implemented by `crates/pbir` (`bicraft_pbir::{read_documents, write_documents, read_dir,
write_dir, validate_documents, check_names}`), on top of the lossless report model in
`crates/report`. The loader rules (PBIR read from `definition.pbir` version 4.0, 3.0 also opening; UTF-8
without BOM; `$schema` major matching) are in [pbix-package.md](pbix-package.md) and
[pbip.md](pbip.md).

Sources: Microsoft's public PBIR JSON schemas (MIT), black-box tests against Power BI Desktop
2.157, 2.158, 2.160 and 2.161, and the packaging facts of pbix-package.md; detailed provenance is kept privately
by the maintainers.

## Sources

| Source | Used for |
|---|---|
| Microsoft's public JSON schemas, <https://github.com/microsoft/json-schemas>, `fabric/item/report/definition/`, commit `49f4a76c` (2026-10-12) | Property names, required properties, schema versions, key order of the contracts. **Vendored** under `crates/pbir/schemas/` (see Licenses). |
| Microsoft's `skills-for-fabric` notes (MIT), <https://github.com/microsoft/skills-for-fabric>, `skills/powerbi-report-cli/references/authoring/filters.md` and `slicers-part-02.md`, commit `ec8d7ec2` (2026-09-24) | The relative date bounds Desktop writes for "last N, today included" and that Top N filters are visual-level only (facts; no text copied) |
| `pbix-package.md` §2 and §6 (Desktop 2.158.1304.0) | File set of `definition/`, UTF-8 without BOM, `$schema` major-version rule |
| A report saved by Power BI Desktop (2.157/2.158 era) as PBIP and as PBIX on the development machine (held locally: not committed, not quoted) | Byte layout, key order, schema versions Desktop writes today. Only structure was looked at (key names, versions, whitespace). |
| Power BI Desktop 2.161.851.0 (Store), black-box, 2026-12-18: two visuals of a synthetic PBIP grouped in its UI and saved, their `visual.json` read; a project with a group written by BIcraft opened | Group members' positions are relative to their group ("Visual groups") |
| Power BI Desktop 2.160.1151.0 (Store), black-box: `Sales[Region]` added in its UI to a synthetic PBIP table that showed `Region[Region]`, saved, its `visual.json` read | The `nativeQueryRef` it gives a second field of the same name (`Region1`) |

## Layout

Paths are relative to the report root (`<Name>.Report/` in a PBIP, `Report/` in a PBIX).

| Path | Model | Notes |
|---|---|---|
| `definition/version.json` | `report.version_extra` (incl. `version`) | `$schema` → `report.schemas["version"]` |
| `definition/report.json` | `theme_collection`, `filter_config`; the rest in `report.extra` | `resourcePackages`, `settings`, `objects`… stay in `extra` |
| `definition/pages/pages.json` | `pages` order (`pageOrder`), `active_page`; rest in `pages_extra` | |
| `definition/pages/<page>/page.json` | `Page` (`name`, `displayName`, `displayOption`, `height`, `width`, `visibility`, `filterConfig`); rest in `Page.extra` | folder = `name` |
| `definition/pages/<page>/visuals/<visual>/visual.json` | `Visual` (`name`, `position`, `visual.visualType`, `parentGroupName`, `isHidden`, `filterConfig`, fields from the query); `visual` object rest in `visual_extra`, top level rest in `extra` | folder = `name`; a group member's `x`, `y` are relative to its group in the file, page positions in the model ("Visual groups") |
| `definition/bookmarks/<name>.bookmark.json` | `report.bookmarks` (raw documents) | order from `bookmarks.json` |
| `definition/bookmarks/bookmarks.json`, `definition/reportExtensions.json`, `…/visuals/<v>/mobile.json`, any other file under `definition/` | `report.resources`, raw bytes, under their path | the model has no typed place for them (see "Model notes") |
| `StaticResources/**`, `CustomVisuals/**` | `report.resources`, raw bytes | |
| `definition.pbir`, `.platform`, `.pbi/**`, everything else | ignored | never written or deleted |

Pages are ordered by `pageOrder`, then any page missing from it by name. Visuals are ordered by
folder name. Bookmarks follow `bookmarks.json` (group children flattened), then the rest by name.

## Versions

`$schema` URLs are `https://developer.microsoft.com/json-schemas/fabric/item/report/definition/<key>/<x.y.z>/schema.json`.

The reader records, per document kind, the **highest** version seen in `report.schemas`
(`version`, `report`, `pages`, `page`, `visual`, `bookmark`, `bookmarks`, `mobile`,
`reportExtensions`). A page or visual whose `$schema` differs from that keeps its own `$schema`
in `extra`, so mixed-version reports round-trip exactly (Desktop leaves untouched visuals at the
version they were written with: the observed report mixes two `visualContainer` versions).

A document an edit gave a property its declared version does not define is written with the newest
vendored minor of the same major, when it follows that one (`raise_schemas`,
`crates/pbir/src/validate.rs`): a sparkline's `ApplyCalculationGroupTo` in a `visualContainer`
2.0.0, or `settings.locale` in a `report` 3.0.0. Every other document keeps its version and its
bytes, one that follows neither version keeps its own, and one that already declares the newest
minor is not read again. Source: the vendored schemas compared with each other; whether Desktop
refuses such a property under the older version was not tried.

Objects created without a schema get `report.schemas[kind]`, else these defaults:

| File | Schema key | Default | Why |
|---|---|---|---|
| `version.json` | `versionMetadata` | 1.0.0 (`version` `2.0.0`) | what Desktop writes |
| `report.json` | `report` | 3.3.0 | latest, what Desktop writes |
| `pages.json` | `pagesMetadata` | 1.1.0 | latest, what Desktop writes |
| `page.json` | `page` | 2.1.0 | latest, what Desktop writes |
| `visual.json` | `visualContainer` | 2.12.0 | Desktop 2.158 writes **2.13.0**, which is not published yet (latest public: 2.12.0, Aug 2026). We write the newest public version so every file we emit validates against a published schema; Desktop accepts any minor of a major it knows. |
| `*.bookmark.json` | `bookmark` | 2.1.0 | latest public; no Desktop sample |
| `bookmarks.json` | `bookmarksMetadata` | 1.0.0 | only version |

## Byte layout

| | Desktop, PBIP | Desktop, PBIX `Report/definition/*` | BIcraft writer |
|---|---|---|---|
| Encoding | UTF-8, no BOM | UTF-8, no BOM | UTF-8, no BOM |
| Indentation | 2 spaces, `": "` | none (minified) | 2 spaces, `": "` (minified inside a PBIX/PBIT, see `pbix-package.md` §9) |
| Line endings | CRLF | — | LF (byte-stable on Windows and Linux) |
| Trailing newline | no | no | no |
| Empty array / object | `[]` / `{}` | `[]` / `{}` | `[]` / `{}` |

Numbers: typed numbers (`height`, `width`, `x`, `y`, `z`) are written without a fraction when
integral (`720`), else as the shortest round-trip decimal. Unmodelled values keep their JSON
number kind; a decimal is re-printed as its shortest round-trip form, which may differ in digits
(never in value) from a 17-digit .NET rendering.

## Key order

Unmodelled keys keep their source order. Typed keys are re-inserted by this rule (`json::merge`):
a typed key that also exists in `extra` takes that slot; otherwise it goes right before the first
`extra` key that comes later in the Desktop order below, or at the end. `$schema` is always first.
Because the order lists match what Desktop writes, a read → write of a Desktop file keeps every
key in place (checked on the real report: all 128 JSON documents re-serialize identically).

| Document | Desktop order (typed keys in bold) |
|---|---|
| `report.json` | `$schema`, **themeCollection**, **filterConfig**, objects, reportSource, publicCustomVisuals, resourcePackages, organizationCustomVisuals, annotations, dataSourceVariables, settings, slowDataSourceSettings |
| `pages.json` | `$schema`, **pageOrder**, **activePageName**, landingPageName |
| `version.json` | `$schema`, version |
| `page.json` | `$schema`, **name**, **displayName**, **displayOption**, **height**, **width**, **filterConfig**, pageBinding, objects, type, **visibility**, visualInteractions, autoPageGenerationConfig, annotations, howCreated |
| `visual.json` | `$schema`, **name**, **position**, **visual**, visualGroup, **parentGroupName**, **isHidden**, annotations, **filterConfig**, howCreated (Desktop puts `filterConfig` after `annotations`, unlike the schema's property order) |
| `position` | x, y, z, height, width, tabOrder, angle |
| `visual` | **visualType**, autoSelectVisualType, query, expansionStates, objects, visualContainerObjects, syncGroup, drillFilterOtherVisuals |

## Reader rules

- Paths may use `\` or `/`; each component must be a valid file name (no `..`, separators,
  `: * ? " < > |`, control characters, trailing dot/space, Windows device names). Duplicate paths
  (ignoring case) are an error. Two paths only macOS takes for one (`straße`, `STRASSE`) are read, reported by
  `report.validate`, and refused when the report is written.
- Documents must be UTF-8 JSON objects without BOM (serde_json's 128-level nesting cap applies).
- Typed properties of the wrong JSON type are errors (`name: 3`, `width: "x"`, `visual: []`).
  `isHidden` is typed only when `true` (a literal `false` stays in `extra`). Position members
  that are not numbers, and unknown position keys (e.g. `angle`), stay in `extra["position"]`
  and are merged back on write.
- Duplicate page / visual / bookmark names, and visuals whose page has no `page.json`, are
  errors (they cannot be represented losslessly).

## Visual groups

A group member's `position.x` and `position.y` are relative to the group its `parentGroupName`
names, and a group's own to its parent group (the page for a top-level group); `z`, `width`,
`height` and `tabOrder` are not. Seen in Power BI Desktop 2.161.851.0 (Store) on 2026-12-18:
Format › Group on a card and a chart both at (40, 40) saved the group at (40, 40) and each member
at (0, 0); a project whose members held page positions opened with them drawn at their numbers
plus the group's. Desktop's upgrade of a legacy layout (2.159.883.0, the committed
`crates/engine/tests/fixtures/layout-oracle/groups` case) keeps the legacy containers' numbers, a
group at (20, 30) inside one at (100, 50) and cards at (10, 10) in it, so the legacy layout holds
them the same way ([legacy-layout-bb.md](legacy-layout-bb.md)).

BIcraft's report model keeps **page positions**, so the engine, the canvas, the renderer and the
snapshot never add offsets. The conversion happens at the file boundary, in
`bicraft_report::groups`: the PBIR and legacy-layout readers add the positions of a visual's
groups (`positions_to_page`, from the outermost group in), and their writers save its page
position less its parent group's (`file_xy`). Where a floating-point sum is not exactly
invertible, the page keeps the numbers read (`Page.read_positions`, never serialized) and a
visual that did not move, in a group that did not move, is saved with them, so a round trip keeps
Desktop's file. A `parentGroupName` naming no visual of the page, or a chain of groups that loops,
leaves the visual at its own numbers on reading and writing alike. BIcraft 0.9.0 and before saved a
member's page position, so Desktop, and BIcraft since, draw those groups' visuals off by the group's
position; the files are read as they are. A top-level group whose members, nested ones included, leave it that way
and all fit in it as page positions was saved so (a group is the box of its members): `report.validate` says it
and `report.repair` puts them back (`crates/engine/src/report_repair.rs`, G645). Group names match exactly,
then ignoring ASCII case, as the engine matches them. Checked in Power BI Desktop 2.161.851.0
(Store) on 2026-12-18 with a nested group `visual.group` made, saved as a PBIP and as a PBIX:
Desktop drew every member at BIcraft's page positions and saved them back unchanged; a member's
`mobile.json` position is its own place on the phone canvas, never relative to a group (groups
do not go on the phone layout), and bookmarks hold no position
([interaction-oracle.md](../dev/interaction-oracle.md#selections-over-several-tables-points-without-data-bookmarks-groups)).

## Fields

`Visual.fields` comes from `visual.query.queryState.<role>.projections[].field`, role by role:

| PBIR field | `FieldRef` |
|---|---|
| `{"Column": {"Expression": {"SourceRef": {"Entity": T}}, "Property": C}}` | `Column { table: T, column: C }` |
| `{"Measure": …same…}` | `Measure` |
| `{"Measure": {"Expression": {"SourceRef": {"Schema": "extension", "Entity": T}}, "Property": N}}` | `Other { raw }`: a measure the report keeps (`reportExtensions.json`). `Schema` names the extension |
| `{"Aggregation": {"Expression": {"Column": …}, "Function": n}}` | `Aggregation { function }` with `n` → `Sum` 0, `Avg` 1, `Count` 2 (distinct count), `Min` 3, `Max` 4, `CountNonNull` 5, `Median` 6, `StandardDeviation` 7, `Variance` 8 (codes from the public `semanticQuery` schema; unknown codes become their number as text) |
| anything else (extra keys, `Schema`, hierarchies, expressions…) | `Other { raw }` |

The raw `query` always stays in `visual_extra`. On write, if `fields` still equals what the raw
query yields, the query is written untouched. Otherwise `queryState` is rebuilt from `fields`
(roles in order of first use): an unchanged binding reuses its original projection (keeping
`queryRef`, `nativeQueryRef`, `active`, `displayName`…), its role object keeps its other keys
(`showAll`, `fieldParameters`), and other query keys (`sortDefinition`, `options`) are kept. New
projections get `queryRef` `Table.Column` / `Table.Measure` / `Sum(Table.Column)` and
`nativeQueryRef` `Column` / `Measure` / `Sum of Column`. A field bound again (another role, e.g.
a scatter chart's `Y` and `Size` both `Sum(Sales.Qty)`, or twice in one role) reuses the
`queryRef` of its first projection, so the query selects it once; only different fields with the
same default name get a numeric suffix. A suffixed copy of the same field (`Sum(Sales.Qty)1`, what
BIcraft wrote before) makes Desktop 2.158 fail the visual's query. `nativeQueryRef` is unique
within the query too: two fields of one name from different tables (`Region[Region]` and
`Sales[Region]`) under one `nativeQueryRef` make Desktop 2.160.1151.0 fail the visual's data
("error retrieving data"). Desktop 2.160.1151.0, asked to add `Sales[Region]` to a table that
already showed `Region[Region]` and saved as PBIP, wrote `queryRef` `Sales.Region` and
`nativeQueryRef` `Region1` with no `displayName`, and headed both columns `Region`. BIcraft
follows: a new projection whose name is taken by another field gets the name plus the first free
number (`Region1`, `Region2`…); names already in the query keep their place, projections of one
field share its name, and a query that names two fields alike is repaired on the next edit.
Aggregation names are matched
case-insensitively and also accept `Average`, `DistinctCount`, `StdDev`, `Var`. No fields left:
the query is dropped when it held only `queryState`, else `queryState` becomes `{}`.

**Per-visual names and hierarchies (M11.13).** A projection's `displayName` (a non-empty string)
is the field's name in that visual ("Rename for this visual"): `FieldBinding::display_name`, read
and written on the projection (set, replaced, or removed when the name is restored; an empty
string is no rename and is kept as written). The legacy layout carries it as
`singleVisual.columnProperties[queryRef].displayName` (legacy-layout-bb.md). A whole hierarchy in a
role is one projection per level whose `field` is
`{"HierarchyLevel": {"Expression": {"Hierarchy": {"Expression": {"SourceRef": {"Entity": T}},
"Hierarchy": H}}, "Level": L}}` with `queryRef` `T.H.L` and `nativeQueryRef` `H L`; in a drill role
the levels carry `active` (the top one `true`, the others `false`). Source: the PBIR Desktop
2.159 wrote for the layout-oracle fixtures (`crates/engine/tests/fixtures/layout-oracle`, a
matrix with a two-level hierarchy on its rows).

**Show value as.** A value field shown as a percentage of a total is one projection whose
`field` divides the field by itself evaluated in a reduced scope:
`{"Arithmetic": {"Left": F, "Right": {"ScopedEval": {"Expression": F, "Scope": [...]}},
"Operator": 3}}`, where `F` is the plain field (a measure or an aggregation). The shapes are
the public `semanticQuery` schema's `QueryArithmeticExpression` (operator 3 is Divide) and
`QueryScopedEvalExpression` ("evaluates an expression in a specified scope"; the scope "can
only be Columns"); `crates/pbir/schemas/semanticQuery/1.4.0/schema.json`. BIcraft reads and
writes three scopes as `FieldBinding::show_as`: empty (percent of grand total), and
`[{"RoleRef": {"Role": "Columns"}}]` (percent of column total) or `[{"RoleRef": {"Role":
"Rows"}}]` (percent of row total), the role whose fields the total keeps, so every column and
hierarchy level of the role is in scope. The projection keeps its field's `queryRef`
(`Sum(Sales.Amount)`, `Sales.Total`) and its `nativeQueryRef` takes the kind's prefix
(`%GT Sum of C`, `%CT`, `%RT`; Desktop writes its UI language's, `%TG`, `%TC`, `%TL` in
French, and shows its own whatever the file says). The field and its percentage are two select
items. Any other `Arithmetic` stays an `Other` field, written as read. BIcraft's form before
2026-12-01 (the role's grouping fields listed in the scope, a `Divide(…)` `queryRef`) is still
read and rewritten in the current form.

**Seen in Desktop.** Power BI Desktop 2.160.1151.0 (Store, French UI, 2026-12-01, black box: a
PBIP BIcraft wrote, the options set through Desktop's field well menus, the PBIP Desktop saved
read back): a matrix's Show value as > Percent of column total and of row total, a column
chart's Percent of grand total (the only kind its menu offers next to No calculation), and Show
items with no data on a matrix's Rows and Columns and on a table's Values. Desktop saved the
`Arithmetic` / `ScopedEval` above with the `RoleRef` scopes, the field's own `queryRef` and
`showAll: true` on the role; besides, it added `"active": true` to the column projections and a
default `sortDefinition` on the chart. BIcraft's writer now produces the same queries (minus
those two additions and the prefix language), and Desktop drew BIcraft's file with the same
percentages as its own. A matrix with `showAll` and a percent of a column or row total lists the
empty category with blank cells and no warning (only the chart's grand total with `showAll` is
flagged, as below). Desktop 2.160's value menu also offers *Customize total calculation*, which
BIcraft does not model. (2.159.1231.0, 2026-11-23, had already drawn BIcraft's earlier form.)
The legacy layout carries the same expression in
`prototypeQuery.Select` (the `SourceRef` aliases resolved as for any field).

**Show items with no data.** The role object's `showAll: true` (`queryState.<role>.showAll`, the
public `visualConfiguration` schema's projection state; the legacy layout's
`singleVisual.showAllRoles`, legacy-layout-bb.md). It is a role's, not a field's: Desktop's
menu item is on each field, and BIcraft's field menu toggles the field's role.
`visual.show_items_no_data` sets or removes it. Desktop 2.159.1231.0 (2026-11-23) lists the
empty categories of a table's role with `showAll` BIcraft wrote, but in a chart whose value is
shown as a percentage of the grand total it leaves them out and flags the visual with a warning
icon, whose details say the two options are not compatible and ask to remove the quick
calculation or untick the option. BIcraft's preview does the same and both commands warn
(`warnings`) when they make that pair; a matrix's percent of a column or row total with `showAll`
lists the empty members with blank cells and no warning (2.160.1151.0, 2026-12-01, above). In a matrix, each subtotal level lists the members with no data of its
show-all fields too (a blank subtotal), so a collapsed level shows the empty members its leaf
rows list (Desktop 2.160.1151.0 does the same: a collapsed matrix of Category and Region with
`showAll` on Rows lists the empty category with a blank subtotal, 2026-12-01).

**Visual calculations.** A projection whose field is `{"NativeVisualCalculation": {"Language":
"dax", "Expression": E, "Name": N}}` (the public `semanticQuery` schema's
`QueryNativeVisualCalc`), with `queryRef` and `nativeQueryRef` `N` as BIcraft writes them; a
projection's `"hidden": true` (visualContainer schema) keeps a field in the query but off the
visual. Read as an `Other` field and written as read; the legacy layout carries both in
`prototypeQuery.Select` and its projections. Commands and evaluation:
[visual-calculations.md](visual-calculations.md).

**Filter cards.** `filterConfig.filters[]` of the report, a page or a visual: `{name, field, type,
filter?, howCreated?, isHiddenInViewMode?, isLockedInViewMode?}`. A card without `filter` has no
condition. `page.filter` / `report.filter` / `visual.filter` without a condition add one with
`type` `Categorical` (a column) or `Advanced` (a measure or an aggregation) and `howCreated`
`User` (*inferred* from the cards Desktop writes for user filters; not checked against a card
Desktop itself added from its Filters pane). `isLockedInViewMode: true` keeps a reader from
changing the card's condition, `isHiddenInViewMode: true` leaves the card out of a reader's
Filters pane (public `filterConfiguration` schema descriptions); the condition still applies.
BIcraft writes the flag `true` or `false` when it is toggled and leaves it out otherwise.

**Top N cards** exist on visuals only: Desktop's Filters pane offers Top N for visual-level
filters and not on page or report filters (Microsoft's `skills-for-fabric` notes, below;
consistent with the audit of the pane). `page.filter` and `report.filter` refuse `top`.

**Relative date and time filters.** A card with `type` `RelativeDate` (days, weeks, months,
years) or `RelativeTime` (minutes, hours) holds one `Between` on the column, its bounds built
from `Now`, `DateAdd {Expression, Amount, TimeUnit}` and `DateSpan {Expression, TimeUnit}`
(public `semanticQuery` schema; `TimeUnit` 0 day, 1 week, 2 month, 3 year, 6 minute, 7 hour). The
card keeps no other settings: the pane reads them back from the bounds. With `U` the period's
unit, `N` the count, `add(e, a, u)` and `span(e, u)`:

| Condition | LowerBound | UpperBound | Source |
|---|---|---|---|
| last N periods, today included | `span(add(add(Now, 1, 0), -N, U), 0)` | `span(Now, 0)` | public (last 10 years) |
| last N periods, today excluded | `span(add(Now, -N, U), 0)` | `span(add(Now, -1, 0), 0)` | inferred |
| next N periods, today included | `span(Now, 0)` | `span(add(add(Now, -1, 0), N, U), 0)` | inferred |
| next N periods, today excluded | `span(add(Now, 1, 0), 0)` | `span(add(Now, N, U), 0)` | inferred |
| last N calendar periods | `span(add(Now, -N, U), U)` | `span(add(Now, -1, U), U)`; today included: `span(Now, 0)` | inferred |
| next N calendar periods | `span(add(Now, 1, U), U)`; today included: `span(Now, 0)` | `span(add(Now, N, U), U)` | inferred |
| this period (day, week, month, year, minute, hour) | `span(Now, U)` | `span(Now, U)` | inferred |
| last N minutes or hours | `add(Now, -N, U)` | `Now` | inferred |
| next N minutes or hours | `Now` | `add(Now, N, U)` | inferred |

"Public" is the shape Microsoft's notes give for Desktop (both `DateSpan` at day, the period on
the inner `DateAdd`); "inferred" rows are BIcraft's, built from the same parts so that the
evaluator's reading of `Between` (a `DateSpan` bound covers its whole span: `>=` its first
instant, `<` the instant after it) gives the days the slicer's relative date shows
(`filters::relative_days`); they are not checked against files Desktop wrote. Weeks start on
Sunday. `Now` is the process's local time (UTC on a server, for every reader:
[data-sources.md](data-sources.md), "Clock"). A relative time filter compares to the instant: the preview reads the clock to the
minute (`view.set_as_of` pins it). Sources: the public `filterConfiguration` 1.3.0 and
`semanticQuery` 1.4.0 schemas; `microsoft/skills-for-fabric` (MIT),
`skills/powerbi-report-cli/references/authoring/filters.md` and `slicers-part-02.md`, commit
`ec8d7ec2` (2026-09-24), read for these facts only.

## Writer rules

- `write_documents` always emits `version.json`, `report.json` (`themeCollection` `{}` when
  unset) and `pages.json` (`pageOrder` from the page list); `page.json` gets `displayOption`
  `FitToPage` when unset (the schema requires it).
- `bookmarks.json` is reconciled with the bookmark list: missing bookmarks are removed from
  `items` (empty groups dropped), new ones appended as `{"name": …}`; its original bytes are kept
  when nothing changed. It is created only when there are bookmarks.
- Kept documents under `definition/pages/<p>/[visuals/<v>/]` are dropped with their page/visual.
- Objects whose names are not valid file names are skipped by `write_documents`;
  `check_names` (and `write_dir`) reject them, as well as two names that are one file on any
  system ([project folders](pbip.md#names-of-files-on-the-three-systems): `STRASSE` and `straße`) and
  resource paths outside `StaticResources/`, `CustomVisuals/`, `definition/`.
- `write_dir` writes only files whose bytes changed, then deletes stale `page.json`,
  `visual.json`, `mobile.json`, `*.bookmark.json` and `bookmarks.json` under `definition/`, and
  `StaticResources/RegisteredResources` files the *previous* `report.json` registered but the
  report no longer has; then removes the folders this left empty (never `definition/pages` or
  `StaticResources/<package>`). A page, visual or bookmark renamed only by letter case leaves its
  old files stale where the file system tells the two names apart. It never touches
  `definition.pbir`, `.platform`, `.pbi/` or other files.
- Numbers are read as the double they were written from (`serde_json`'s `float_roundtrip`), so a
  coordinate of 17 digits is written back as it was. Checked with what precedes by the generated
  reports of `crates/pbir/tests/generated.rs` (G480).

## Font families

Sources: Power BI Desktop 2.160.1151.0 (Store, French UI), a report generated by BIcraft whose
titles were given different `fontFamily` literals, with the computed style of each title read
in Desktop's report view. A bare face name that is not an installed Windows family, such as
`'Segoe UI Bold'`, drew in the browser's default serif font; the list Desktop writes when the
face is picked in its Format pane, `'''Segoe UI Bold'', wf_segoe-ui_bold, helvetica, arial,
sans-serif'`, drew in Segoe UI Bold. `Segoe UI Semibold` alone drew correctly (Windows has a
family of that name), and text box runs were expanded by Desktop itself. BIcraft writes the
Segoe UI faces (`Segoe UI`, `Segoe UI Light`, `Semilight`, `Semibold`, `Bold`) as that list in
`visual.format`, `visual.set_title` and theme `visualStyles` edits
(`theme::font_family_list`); other families are written as given.

## Custom themes

A custom theme is three things that must agree (public `report` schema `ThemeCollection` /
`ResourcePackage`; checked against Power BI Desktop 2.158, Store edition):
`StaticResources/RegisteredResources/<file>.json` (the theme JSON), an item `{name: <file>, path:
<file>, type: "CustomTheme"}` in the `RegisteredResources` package of `resourcePackages`, and
`themeCollection.customTheme = {name: <file>, reportVersionAtImport, type:
"RegisteredResources"}`. `reportVersionAtImport` is `{visual, report, page}` (report schema 3.x) or a
version string (1.x/2.x). Desktop opens a report with a custom theme and no `baseTheme` (it uses its
default base theme). `theme_edit.rs` writes exactly this; `write_dir` deletes the file of a replaced
theme because the previous `report.json` registered it. Desktop's built-in visual styles take
precedence over the theme's `textClasses` for visual titles and axis labels (observed: a custom
`textClasses.title`/`label` alone left them unchanged, while `dataColors` and `visualStyles` applied).

BIcraft's built-in themes (`theme.set {builtin}`, View › Themes, 2026-11-19) are installed
exactly as a custom theme JSON: the file holds a `CustomTheme` named after the theme (`BIcraft
Dusk`), not a Desktop base theme, so Desktop and the service see an ordinary custom theme. The
documents (`crates/visuals/themes/`) are BIcraft's own, written to the public report theme
schema 2.157 (`name`, `dataColors`, `foreground`, `foregroundNeutralSecondary`, `background`,
`tableAccent`, the sentiment and divergent colours, `hyperlink`, four `textClasses`; the dark
ones a `visualStyles.page.*` background and outspace and a `visualStyles.*.*` background), and
validate against it without warnings. Not opened in Desktop yet.

## Chart specifics, page types, interactions, mobile layout

Sources: the public `page` 2.1.0, `visualConfiguration` 2.7.0, `visualContainerMobileState` and
`semanticQuery` schemas; the public report theme schema (object and property names per
visual); and a report written by BIcraft, opened and re-saved by Desktop 2.158.1304.0 (what it
keeps or rewrites); detailed provenance is kept privately by the maintainers. Implemented in
`crates/engine/src/visual_extras.rs`.

| Feature | Where | Shape |
|---|---|---|
| Axis range / scale | `objects.categoryAxis` (x), `valueAxis` (y) | `start`, `end` (a number literal, or a Measure expr as the format pane's fx writes it: the bound follows the measure, evaluated in the visual's filter context without its categories; `visual.axis {min_measure, max_measure}`), `logAxisScale`, `gridlineShow/Color/Thickness/Style`, `labelDisplayUnits`, `labelPrecision`, `showAxisTitle`, `titleText`, `invertAxis`, x `axisType` `'Categorical'`/`'Scalar'` |
| Axis titles | `showAxisTitle` per axis, in the visual or its theme's `visualStyles` | Power BI Desktop 2.160.1151.0 drew a scatter chart under a theme whose `*` style sets `showAxisTitle: false` without axis titles; the renderer now honours the setting on each scatter axis (it drew both titles whenever both axes showed) |
| Scatter colour, gridlines, axes | `dataPoint` `fill` / `defaultColor`, `categoryAxis.gridlineShow` (scatter chart without a legend) | Power BI Desktop 2.160.1151.0 (2026-12-04, synthetic scatters of 40 points, 300 to 900 px wide): a `fill` with no selector or a `defaultColor` with none coloured every dot; a `fill` whose `metadata` selector names the Y or the X measure was ignored (the theme's first colour); vertical gridlines followed `categoryAxis.gridlineShow` (on unless set false, in the visual or its theme's `*` style), not the Y axis' setting; both axes were made nice as a column chart's value axis (X 0 to 18 by 5 at 840 px, 0 to 20 by 10 at 240 px, Y 0 to 35 by 10 at 178 px and by 5 at 408 px), no room added past the last dot. BIcraft draws the same; a template that wants one dot colour sets `fill` with no selector |
| Line chart value axis | `valueAxis` with no `start` | Power BI Desktop 2.160.1151.0 (2026-12-04, synthetic line charts 300 × 170 px of six points): lines from 30, 40, 45, 50, 55, 60 and 125 up to 100, 168 or 285 all had axes starting above zero (ticks 50 and 100, 60 to 100, 100 and 200, 100 to 300). BIcraft makes the data range nice (`axes::scale`) and no longer widens it to zero when the smallest value is under half the largest; at that height Desktop's ticks were sparser than BIcraft's for spans of 45 to 60 (50 and 100 where BIcraft wrote 40 to 100 by 20); since 2026-12-08 a short axis (two tick intervals) takes d3 v3's step (`axes::scale`) and BIcraft draws 50 and 100 too |
| Signed axis ticks | a measure's format string whose positive section starts with `+` (`+0;-0;0`) | Power BI Desktop 2.160.1151.0 (2026-12-04) wrote "+100" and "0" on the value axis of a column chart and of a line chart of such a measure; BIcraft now writes the plus sign on positive ticks too |
| Hidden secondary axis of a combo | `valueAxis` `secShow`, `secStart`, `secEnd` (line and clustered column chart) | Power BI Desktop 2.160.1151.0 (2026-12-04, a Pareto of six columns from 40 to 5 and a cumulative line from 40 % to 100 %, 400 × 230 px): `secShow` false with `secStart` -1 and `secEnd` 1.12 kept the line on its own scale (high in the plot) and drew no secondary labels or tick stubs, with `valueAxis.show` true or false; `secShow` false without a range drew the line on the columns' axis (along zero); `secShow` true, or the range alone, drew the secondary labels and stubs (with white `secLabelColor`, the stubs alone). BIcraft draws the same. To hide the secondary axis and keep the line's scale, a template sets `secShow` false next to `secStart`/`secEnd` |
| Legend alignment, line markers | `legend.position`; `lineStyles.showMarker`, `markers.show` (line chart) | Power BI Desktop 2.160.1151.0 (2026-12-04, line charts of two measures, 600 × 170 px): a `TopRight` legend ended about 9 px before the visual's right edge, a `TopCenter` one was centred, `Top` started at the left; BIcraft now places them so. The final check of the templates the same day drew every entry of the supply chain template's `TopRight` legend ("A", "B", "C"); BIcraft draws every entry that fits whole (until 2026-12-08 it left out a one-letter last entry of a right-aligned row). `lineStyles.showMarker` true drew markers on every line without a selector and on that line only with a `metadata` selector; `markers.show` true, with or without a selector, drew none (BIcraft draws the same). Desktop 2.160.1233.0 (2026-12-08) read the `metadata` entry only beside another line: on a line chart of one measure or a combo of one line it drew no markers for it, true or false, and BIcraft now draws the same ([chart-labels.md](chart-labels.md#line-markers-per-series-need-a-second-line-2026-12-08)) |
| Navigator button shape | `shape` (`tileShape`, `rectangleRoundedCurve`) of `pageNavigator` | Power BI Desktop 2.160.1151.0 (2026-12-04, three navigators with `rectangleRoundedByPixel` and a curve of 18): the entry with `{"id": "default"}` rounded every button, the selected one too; the same entry without a selector, or with `{"id": "selected"}`, left them square. BIcraft reads the shape from the `default` entry only, and `visual.format` writes a navigator's `shape` there |
| Secondary axis | combo charts: `valueAxis.sec*` (`secShow`, `secStart`…); line/area charts: `y2Axis` (`show`, `sec*`) | no gridline / invert properties |
| Constant line | `objects.y1AxisReferenceLine` / `xAxisReferenceLine` | entry per line, `selector: {id: "1"}` (ids: max + 1 per object); `show`, `displayName`, `value` (a number literal, or `{expr: {Measure: {Expression: {SourceRef: {Entity}}, Property}}}`: the line follows the measure, evaluated in the visual's filter context without its categories; `visual.analytics {lines: [{value_measure}]}`), `lineColor`, `style`, `width`, `position`, `dataLabelShow`…; without `transparency` Desktop 2.160.1233.0 draws constant, average and maximum lines at 50 % ([chart-labels.md](chart-labels.md#analytics-lines-are-half-transparent-by-default-2026-12-08)) |
| Min / max / average / median / percentile | `objects.referenceLine` | `selector: {metadata: <series queryRef>, id}` (Desktop's key order); `value` = `{expr: {Aggregation: {Expression: {SelectRef: {ExpressionName: <queryRef>}}, Function: 3/4/1/6}}}` or `{expr: {Percentile: {Expression: …, K: 0.75}}}` (Desktop drops `Exclusive: false`) |
| Trend line | `objects.trend` | one entry, no selector |
| Forecast (**unchecked**) | `objects.forecast` (line charts, continuous x axis: Microsoft Learn) | `selector: {metadata: <series queryRef>, id}`; `transform: {algorithm: "Forecast", parameters: [{Literal: {Value: "7D"}, Name: "Unit"}, ForecastLength, IgnoreLast, ConfidenceLevel, MaxSeasonality?]}`, every parameter a double. No public schema describes `transform`: this is BIcraft's own shape, not compared with a file Desktop saved. Drawn as BIcraft's own estimate ([render.md](../dev/render.md#analysis-lines-forecasts-and-error-bars)) |
| Error bars (**unchecked**) | `objects.error` (bar, column, clustered and 100% charts, line chart, both combos, ribbon chart: the theme schema's types) | one entry per series, `selector: {metadata: <series queryRef>}` (no `id`); `enabled`, `errorRange`, then the theme schema's `bar*`, `marker*`, `label*`, `tooltip*` and, on line charts only, `shade*` properties. `errorRange` is typed `Other` and no public schema describes its value: BIcraft writes `{kind: "ErrorRange", explicit: {isRelative: <bool>, upperBound: {expr: <measure or aggregation>}, lowerBound: {expr: …}}}`, its own choice, not checked against a Desktop-saved file; relative bounds are read as series value + bound. Learn also lists bounds given as percentages and symmetrical bounds; how a file writes them is not known, so `visual.analytics` has neither. Drawn per series, with `label*`, `marker*` and `tooltip*` ([render.md](../dev/render.md#analysis-lines-forecasts-and-error-bars)): with a legend each legend series at its own points (the legend's value carries the one entry); on stacked and 100 % columns and bars at the top of the series' segment, each bound as far from that top as from the series' value (the `error` object has no property choosing the stack's top or the segment's: BIcraft's reading, unchecked); on combo charts on both the columns and the line; with a legend, a combo's line (one series over the legend's rows) takes its bounds summed over those rows, as its value is, and shows a bound only where every row has one (BIcraft's reading: exact for bounds that add up like the line's measure). Area charts (plain, stacked, 100%) have no `error` object in the public theme schema 2.159, so `visual.analytics` refuses error bars there |
| Ratio line (**unchecked**) | `objects.ratioLine` (scatter chart) | one entry, no selector; `show`, `displayName`, `lineColor`, `style`, `width`, `transparency` (theme schema). BIcraft draws it from the origin through (Σx, Σy), its own reading |
| Symmetry shading (**unchecked**) | `objects.plotAreaShading` (scatter chart) | one entry, no selector; `show`, `displayName`, `upperShadingColor`, `lowerShadingColor`, `transparency` (theme schema); drawn above and below the y = x line |
| Anomaly detection (**unchecked**) | `objects.anomalyDetection` (line chart: the theme schema's only type) | one entry, `selector: {metadata: <series queryRef>}` (no `id`); `show`, `displayName`, `markerShow`, `markerShape` (`circle`, `square`, `diamond`, `triangle`, `droplet`), `markerShapeSize`, `markerColor`, `markerTransparency`, `confidenceBandShow`, `confidenceBandStyle` (`fill`, `line`, `none`), `confidenceBandColor`, `transparency` (theme schema). No public source names the sensitivity's property: BIcraft writes `transform: {algorithm: "AnomalyDetection", parameters: [{Literal: {Value: "70D"}, Name: "Sensitivity"}]}` (the forecast's shape), its own choice. Microsoft Learn ("Anomaly detection"): line charts with a time series axis, no legend, one value and no secondary values, at least four points, no forecast or min, max, average, median and percentile lines beside it; `visual.analytics` refuses those combinations. The expected range and the anomalies are BIcraft's own estimate (a centred moving median and the residuals' median absolute deviation, `crates/render/src/anomaly.rs`), not the SR-CNN model Learn names. The explanations are BIcraft's own ranking (`visual.explain_anomaly`, [analyze-point.md](../dev/analyze-point.md#explain-an-anomaly)), not Power BI's; Explain by's saved fields are not modelled |
| Small multiples | role `Rows` in `query.queryState` (Desktop orders it before `Y`); `objects.smallMultiplesLayout` (`layoutType 'custom'`, `rowCount`, `columnCount`); `objects.subheader` | |
| Report-page tooltip | `visualContainerObjects.visualTooltip` | `show: true`, `type: 'Canvas'`, `section: '<page name>'` |
| Tooltip / drillthrough page | `page.type` `Tooltip`/`Drillthrough`; `page.pageBinding {name, type, parameters, referenceScope?, acceptsFilterContext?}` | Desktop writes `parameters: []` when empty; `acceptsFilterContext: "None"` = keep-all-filters off; `referenceScope: "CrossReport"`; drillthrough fields = page filters with `howCreated: "Drillthrough"` plus parameters `{name, boundFilter, asAggregation?, fieldExpr}` |
| Back button | `actionButton`: `objects.icon [{properties: {shapeType: 'back'}, selector: {id: "default"}}]`, `visualContainerObjects.visualLink {show: true, type: 'Back'}`, `drillFilterOtherVisuals: true`, `howCreated: "InsertVisualButton"`; Desktop inserts it at 0,0, 100 x 40 | without the `default` selector the icon is not drawn |
| Interactions | `page.visualInteractions [{source, target, type}]` | `DataFilter`, `HighlightFilter`, `NoFilter`; `Default` is never written |
| Mobile layout | `pages/<p>/visuals/<v>/mobile.json` | `{$schema, objects?, visualContainerObjects?, position: {x, y, z, height, width, tabOrder?}}`; Desktop 2.158 rewrites it as `visualContainerMobileState` 2.8.0 (unpublished) and adds `tabOrder`; we write 2.7.0. A visual placed anew gets the highest `z` of the page's mobile layout plus one (Microsoft Learn, "Create an initial layout": each dragged visual is its own layer, on top). `objects` and `visualContainerObjects` are the public schema's "mobile specific formatting changes" (`visual.mobile_format`); BIcraft reads them as overrides of the visual's own, per object, an entry with the same selector replacing its properties one by one and any other entry added (Learn, "Optimize visual formatting for mobile layout": a changed setting is disconnected from the desktop layout). Power BI Desktop 2.159.1231.0 (2026-11-23) saves a `mobile.json` BIcraft wrote back with the same content (CRLF line endings) and draws each visual on its phone canvas (324 CSS pixels wide) at the file's `position`, 1:1; a title set in `visualContainerObjects` shows on the phone only; its canvas scrolls to 3600 high and its grid cells are 18 wide by 20 high, which BIcraft's phone canvas and `visual.mobile {snap: true}` take since 2026-11-24 (docs/gaps.md G72). In a legacy layout they are the container's `singleVisual.mobileObjects` / `mobileVcObjects` beside `layouts` id 1 |

The theme schema has no axis label-angle or tick-mark property. The forecast, error-bar, ratio-line,
symmetry-shading and anomaly-detection rows come from the public report theme schema 2.157
(`crates/visuals/schemas/`) and, for anomaly detection's limits, Microsoft Learn; none was compared with a file Desktop saved. Lines on every object
also take `transparency` where the theme schema lists it (not on `forecast`).

### Conditional formats of a table's values (the dialog)

Sources: Microsoft Learn "Apply conditional table formatting in Power BI" (the dialogs' controls:
Gradient, Rules with an "and" condition, Field value, empty values, Apply to, data bars, icons,
web URL); the public report theme and semantic query schemas (`FillRule`, `Conditional`, `And`,
`Comparison`); the gradient's shape as Desktop 2.159.883.0 wrote it in the layout oracle's
corpus (`linearGradient2` with `nullColoringStrategy`). Implemented in
`crates/engine/src/visual_conditional.rs` (written and read), `preview_format.rs` (evaluated) and
`crates/ui/src/conditional_dialog.rs` (the dialog).

| Dialog control | Written as |
|---|---|
| Minimum / Center / Maximum: lowest, middle, highest value | the stop without `value` (`linearGradient2` / `linearGradient3` `min`, `mid`, `max` `{color}`) |
| Minimum / Center / Maximum: Number | the stop's `value` literal beside its `color` |
| Minimum / Center / Maximum: Percent (BIcraft's; not in Desktop 2.160's dialog) | the stop's `value` is the Percent rules' `RangePercent` bound below over the gradient's `Input`, beside its `color` |
| How should we format empty values? | `nullColoringStrategy.strategy` `'asZero'`, `'noColor'` or `'specificColor'` with `color`; Don't format writes nothing |
| Apply to | the selector's `dataViewWildcard.matchingOption` 1 (values), 0 (values and totals), 2 (totals) |
| If value `op` x and `op2` y | one `Conditional` case whose condition is `And` of two `Comparison`s (kinds 0 `=`, 1 `>`, 2 `>=`, 3 `<`, 4 `<=`); "is blank" compares with a `null` literal |
| Icons: layout, alignment | `values.icon` `{kind: "Icon", layout: 'Before' / 'After' / 'IconOnly', verticalAlignment: 'Top' / 'Middle' / 'Bottom', value: {expr: Conditional}}` |
| Data bars | `columnFormatting.dataBars` with `selector.metadata` only: `positiveColor`, `negativeColor`, `axisColor`, `reverseDirection`, `hideText` (Show bar only), `minValue` / `maxValue` when a number |
| Web URL | `values.webURL` `{expr: <field>}` |

Rules' **Percent** bounds ("Percent" beside a rule's value; Power BI Desktop 2.160.1151.0,
2026-12-01, a table's font colour rule `>= 20 Percent and < 60 Percent` on our synthetic model,
saved and read back) are a `RangePercent` of the rule's field:

```json
{"RangePercent": {
  "Min": {"ScopedEval": {"Expression": {"Aggregation": {
           "Expression": {"ScopedEval": {"Expression": <field>, "Scope": [{"AllRolesRef": {}}]}},
           "Function": 3}}, "Scope": []}},
  "Max": <the same with Function 4>,
  "Percent": 0.2}}
```

`Percent` is the fraction (a JSON number, 20 % → 0.2). BIcraft writes that shape since
2026-12-01 and reads it as `percent: true`; it still reads the `Min + (Max - Min) * p`
`Arithmetic` it wrote from 2026-11-25: Desktop 2.160 drew nothing at all for a column chart
whose rules had that shape and read such gradient stops as the lowest and highest value. The
rules' value types in Desktop 2.160 are Number and Percent (no Percentile).

The gradient's **Percent** stops (since 2026-11-27, G54) take the same shape as the stop's
`value`. Desktop 2.160.1151.0's gradient dialog offers no Percent or Percentile stop (Minimum:
Lowest value or Custom; Maximum: Highest value or Custom; a Custom stop is saved as a `D`
literal). It drew a table's background gradient whose minimum BIcraft wrote as a 50 %
`RangePercent` and whose maximum was the highest value (the values below 50 % in the minimum
colour), but **no colour at all** when both stops were `RangePercent` (50 % and 90 %, with or
without `nullColoringStrategy`); its dialog shows such stops as the lowest and highest value. The viewer places the stop at `p` % of the visual's
lowest to highest value. Percentile stops are not written. Desktop also writes the gradient's
`nullColoringStrategy` (`'asZero'`) when the dialog is confirmed. The data bars' and icons'
shapes **were not compared with a file Desktop formatted** through these dialogs.

### Conditional formats of a chart's data points

Sources: the public visual container schema (`objects.dataPoint` entries, `selector` with
`data` and `metadata`); the report theme schema (`dataPoint.fill`); a clustered column chart
whose data colour Desktop 2.159.883.0 formatted with a gradient (the layout oracle's corpus,
`tests/fixtures/layout-oracle/visuals/desktop`). Implemented in
`crates/engine/src/visual_conditional.rs`.

On a chart with one value field, Desktop writes the conditional data colour (gradient, rules
or field value, the colour as `{solid: {color: {expr: …}}}`) in a `dataPoint` entry whose
selector is `{data: [{dataViewWildcard: {matchingOption: 1}}]}` with **no** `metadata`; the
series' own static colour stays in its separate `{metadata: <queryRef>}` entry. BIcraft wrote
the series' `metadata` beside the wildcard until 2026-12-03 when the author named the series,
and Desktop drew such bars in the default colour (Care template, reported by the maintainers;
the capture was not kept). Since then a chart with one value field gets Desktop's selector
whatever `series` says. With several value fields BIcraft keeps `metadata` beside the
wildcard to say which series is formatted, its own choice, **not compared with a file Desktop
saved**.

**Line and clustered column combo.** Power BI Desktop 2.160.1151.0 (a combo chart with one
column measure in `Y` and one line measure in `Y2`, a field-value colour on the columns,
generated by BIcraft): with `metadata` beside the wildcard the columns kept their static
colour; without it they took the measure's colours, one per category. The line values do not
count as value fields there, so a combo with one column value gets Desktop's selector
(`Ctx::line_values`). The same file showed the secondary axis whenever `valueAxis.secShow` was
not false, even with the primary axis hidden (`valueAxis.show` false); only `secShow: false`
hid it, and the renderer now follows that.

Its tick strokes (Power BI Desktop 2.160.1151.0, French UI, 2026-12-04; four combos BIcraft
generated, column `[Total]` and line `[Margin %]` by region, captured with
`oracles/render-oracle/capture.ps1`): short strokes inside the plot mark the secondary axis'
ticks while the value axis gridlines show, also when `secLabelColor` is the page's white;
with `valueAxis.gridlineShow` false neither the gridlines nor those strokes are drawn. The
renderer follows that: the strokes go with the gridlines, not with the labels' colour.

### Conditional formats of the container and of labels

Sources: Microsoft Learn "Conditional formatting in Power BI visuals" (titles and subtitles
expression-based, cards' labels) and "Create expression-based titles and subtitles" (the
Title and Subtitle text's fx, a text field, Field value only); the public visual container
schema (`visualContainerObjects` with `title`, `subTitle`, `background`, `border`); the report
theme schema 2.157 (`labels.color`, `categoryLabels.color`). Implemented in
`crates/engine/src/visual_conditional.rs`; **not compared with a file Desktop saved**.

| Format | Where | Shape |
|---|---|---|
| Title / subtitle from a field | `visualContainerObjects.title` / `subTitle`, the entry without selector, `properties.text` | `{expr: <Measure or Aggregation>}` (a column through `Min`) |
| Title, subtitle colour; title background; visual background; border colour | `visualContainerObjects.title.fontColor`, `subTitle.fontColor`, `title.background`, `background.color`, `border.color`, the entry without selector | the rule as on any colour: `{solid: {color: {expr: FillRule / Conditional / field}}}`, beside the entry's plain properties |
| Data label colour (charts), category label colour (cards) | `objects.labels.color`, `objects.categoryLabels.color` | the entry `selector: {data: [{dataViewWildcard: {matchingOption: 1}}]}`, as `dataPoint.fill` |

| Axis label and title colours, legend colour (G54) | `objects.categoryAxis.labelColor` / `titleColor`, `valueAxis.labelColor` / `titleColor`, `legend.labelColor` | the entry without selector: one value for the whole visual |
| Gauge target, target label and callout colours; KPI indicator, goal, distance and status colours (G54) | `objects.dataPoint.target`, `target.color`, `calloutValue.color`; `indicator.fontColor`, `goals.goalFontColor` / `distanceFontColor`, `status.goodColor` / `neutralColor` / `badColor` | the entry without selector (report theme schema 2.159 names) |
| A new card's value, label, fill, outline and accent bar colours (G54) | `objects.value.fontColor`, `label.fontColor`, `fillCustom.fillColor`, `outline.lineColor`, `accentBar.color` of a `cardVisual` | the `{"id": "default"}` entry, where the card's plain values are: one colour for all its cards |

A container format is one value for the whole visual: it has no selector, so no series and no
"Apply to". The whole-visual object formats of the last three rows (`visual.conditional` targets
`category_axis_color`, `category_title_color`, `value_axis_color`, `value_title_color`,
`legend_color`, `target_color`, `target_label_color`, `callout_color`, `indicator_color`,
`goal_color`, `distance_color`, `good_color`, `neutral_color`, `bad_color`, `card_value_color`, `card_label_color`,
`card_fill_color`, `card_outline_color`, `card_bar_color`, or the
`{object, property}` of one of them) are BIcraft's choice of selector (none, or a new card's state); they follow the
schemas and were **not compared with a file Desktop saved**. The viewer evaluates its field in the visual's filter context without its grouping
(a gradient whose stops have no value gives its lowest colour).

## Text boxes, images, buttons and page format

Sources: the public report theme schema 2.157 (`crates/visuals/schemas/`, MIT: the
`paragraphs` definition, `visualLink`, `icon.shapeType`, the page objects `background`,
`outspace`, `displayArea` and `pageSize`); a text box written by Power BI Desktop 2.158 in the
layout oracle's corpus (`crates/engine/tests/fixtures/layout-oracle/visuals/desktop/`); the
report schema's `ResourcePackage` items. Implemented in `crates/engine/src/rich.rs` (ROADMAP
M11.20).

| Object | Where | Shape |
|---|---|---|
| Text box text | `visual.objects.general[0].properties.paragraphs` | `[{textRuns: [{value: "text", textStyle?: {fontFamily, fontSize: "14pt", fontWeight: "bold", fontStyle: "italic", textDecoration: "underline", color: "#118DFF"}, url?}], horizontalTextAlignment?: "left"/"center"/"right"}]`; an empty paragraph is one run with `value: ""` |
| Dynamic value ("+ Value") | the run's `value` is `{propertyIdentifier: {objectName: "values", propertyName: "expr"}, selector: {id}}`; `objects.values[{properties: {expr: {expr: <Measure / Aggregation>}}, selector: {id}}]` | BIcraft names the ids `value1`, `value2`… in run order (any string is read) |
| Dynamic value underline | none in the file | Power BI Desktop 2.160.1151.0 draws a thin coloured line under each dynamic value of a text box in its report view (its own element style, the same on every report); static text has none, and the file holds no property for it, so BIcraft writes nothing and draws none |
| List paragraph | `listType: "bullet"` / `"number"` on the paragraph | **BIcraft's choice, not seen in a Desktop file yet** (the theme schema's `paragraphs` lists only `horizontalTextAlignment` and `textRuns`): Desktop is expected to ignore the key; docs/gaps.md G52 |
| Image file | `StaticResources/RegisteredResources/<name><16 digits>.<ext>` and an item `{name, path, type: "Image"}` of the `RegisteredResources` package in `report.json` `resourcePackages` (legacy layout: item type 100) | the digits come from the bytes (the same image is stored once), as for custom themes |
| Image visual | `objects.general[0].properties.imageUrl = {expr: {ResourcePackageItem: {PackageName: "RegisteredResources", PackageType: 1, ItemName}}}`; `objects.imageScaling[0].properties.imageScalingType = 'Normal' / 'Fit' / 'Fill'` | |
| Action (buttons, images, shapes) | `visualContainerObjects.visualLink[0].properties` | `show`, `type` (`Back`, `Bookmark`, `Drillthrough`, `PageNavigation`, `Qna`, `WebUrl`, `ApplyAllSlicers`, `ClearAllSlicers`; the schema also has `DataFunction`), `navigationSection` (a page name), `drillthroughSection` (a drillthrough page), `bookmark`, `webUrl`, `tooltip`; off = `show: false` |
| Button icon | `objects.icon[{properties: {shapeType}, selector: {id: "default"}}]` | `blank`, `leftArrow`, `rightArrow`, `back`, `reset`, `help`, `information`, `qna`, `bookmarks`, `applyAllSlicers`, `clearAllSlicers` (schema); Insert › Buttons writes the action that goes with Back, Bookmark, Q&A and the two slicer buttons |
| Button states | the state entries of `text`, `fill`, `icon`… (`selector: {id: "default" / "hover" / "press" / "disabled"}`) | see "State selectors" in [visual-options.md](visual-options.md) |
| Navigators | `pageNavigator`, `bookmarkNavigator` visuals | inserted without objects |
| Shape (Insert › Shapes) | `visualType: "shape"`, `objects.shape[{properties: {tileShape: '<shape>'}}]` without selector, `drillFilterOtherVisuals: true`, `howCreated: "InsertVisualButton"` (`shape.add`) | `tileShape` is one of the 23 values of the public report theme schema's `visual-shape` (`rectangle`, `rectangleRounded`, `oval`, `line`, `triangleIsoc`, `triangleRight`, `arrow`, …); its adjustments (`rectangleRoundedCurve`, `hexagonSlant`…) sit in the same entry. Fill (`fill.fillColor`, `transparency`, `show`) and outline (`outline.lineColor`, `weight`, `transparency`, `show`) go to the `default` state entry, rotation (`rotation.shapeAngle`) without selector, where the render captures found Desktop reads them ([visual-options.md](visual-options.md), "State selectors"). BIcraft's own choices, not compared with a file Desktop inserted: the default size (300 × 200, a line 300 × 40) and writing no default fill or outline; the rotation property (`shapeAngle`, the schema's "Shape rotation"; `angle` is read too) |
| Canvas background | `page.json` `objects.background[0].properties` | `color: {solid: {color: '#RRGGBB'}}`, `transparency: 20D`, `image: {image: {name: '<item>', url: <ResourcePackageItem>, scaling: 'Normal' / 'Fit' / 'Fill'}}` |
| Page colour without `transparency` | the same, `color` alone | Power BI Desktop 2.161.851.0 (2027-01-01) showed `#1F1F1F` as `#3B3B3B`, an eighth of white; with `transparency: 0D`, as `page.format` writes it, in its colour |
| Wallpaper | `objects.outspace[0].properties` | the same three properties |
| Image behind a plot | `visual.objects.plotArea[0].properties` | `image` as above and `transparency` (`image.set` with `part` `plot_area`), on the fifteen visuals of the theme schema's `plotArea.image`; how Desktop scales it was not seen |
| Vertical alignment | `objects.displayArea[0].properties.verticalAlignment` | `'Top'` / `'Middle'` |
| Page size | `page.json` `width`, `height` | 16:9 = 1280 × 720, 4:3 = 960 × 720, Letter = 816 × 1056, Tooltip = 320 × 240 (the theme schema's `pageSize.pageSizeTypes`; BIcraft writes only the dimensions) |

### Shapes in Desktop

Power BI Desktop 2.160.1151.0 (Store edition, 2026-12-01) drew the 23 tile shapes of a PBIX
`bicraft` wrote (`shape.add`, 180 × 140 each, no adjustment, fill or outline written), captured
with `oracles/render-oracle/capture.ps1` and measured on the capture. Without adjustments Desktop's
rounded and cut corners are a quarter of the shorter side (`rectangleRounded`, `tabCutCorner`,
`tabCutTopCorners`, `tabRoundCorner`, `tabRoundTopCorners`: about 35 px), the by-pixel tiles
about 27 px (`rectangleRoundedByPixel`) and 25 px (`tabCutTopCornersByPixel`), and the arrow's
head, like the chevron's and the pentagon arrow's point, half the height (45° sides); BIcraft drew
smaller corners (a twentieth of the shorter side, 10 px, a fifth) and a head of 40 % of the width,
and takes Desktop's sizes since (`default_corners_and_arrow_head_follow_desktop`). How a written
adjustment maps to a size, and what Desktop's Format pane shows as the default percentage, were
not observed. Alike in both: the rectangle, oval, line, triangles, chevron, pentagon arrow,
trapezoid and pill. Still different: the heart (Desktop's lobes are fuller, its notch shallower
and its point rounded), the speech bubble (Desktop's body is about 89 % of the height with a
narrow tail from 12 % to 25 % of the width whose tip is under its left end; BIcraft's 80 %, tail
from 15 % to 35 %), and smaller offsets on the pentagon (shoulders at 34 % of the height, not
38 %), hexagon and parallelogram (slant about 41 px, not 45) and octagon (cut about 46 px, not
41).

Image bytes are untrusted. `image.add`, `image.set` and `page.format` take at most 16 MB, type
the bytes by their content (PNG, JPEG, GIF, WebP, BMP, SVG; a `.png` name on text is refused) and
decode them with the renderer's decoder before storing them (raster: at most 16 million pixels
and 16,384 pixels a side, under `catch_unwind`; SVG: parsed with every reference outside the
bytes resolved to nothing, docs/dev/render.md). WebP is stored with a warning:
Desktop's Insert image dialog does not offer it.

## Report settings (`report.settings`, File › Options and settings)

Desktop's Options › Current file › Report settings are saved with the report. BIcraft writes them
with `report.settings` (`crates/engine/src/report_settings.rs`) and shows them on File › Options
and settings (`crates/ui/src/options_page.rs`). Sources: the public report schema 3.3.0
(`ExplorationSettings`, `ReportFormattingObjects`, vendored under
`crates/pbir/schemas/report/3.3.0/`) for the names, Microsoft Learn for the meanings: "Format
filters in Power BI reports" (`power-bi/create-reports/power-bi-report-filter`, dated 2026-10-21:
the Filters pane's eye, "Allow users to change filter types", persistent filters), "Let users
personalize visuals in a report" (`power-bi/create-reports/power-bi-personalize-visuals`),
"Drillthrough in Power BI reports" (`power-bi/create-reports/desktop-drillthrough`). No Desktop
file was compared; defaults marked *inferred* are our choice.

| Parameter | Desktop option (Learn) | `report.json` | Absent means |
|---|---|---|---|
| `persistent_filters` | "Don't allow end users to save filters on this file in the Power BI service" (checked = `false`) | `settings.isPersistentUserStateDisabled: true` when off, removed when on | allowed |
| `personalize_visuals` | Personalize visuals | `settings.allowInlineExploration`, written either way | off (*inferred*) |
| `cross_report_drillthrough` | Cross-report drillthrough (of the target report) | `settings.useCrossReportDrillthrough`, written either way | off (*inferred*) |
| `allow_change_filter_types` | Filtering experience: "Allow users to change filter types" | `settings.allowChangeFilterTypes`, written either way | off (*inferred*, like `defaultDrillFilterOtherVisuals`; a new report writes `true`) |
| `filter_pane_visible` | the eye next to Filters (hidden from readers in reading mode) | the `objects.outspacePane[]` entry without a selector: `properties.visible` `{"expr": {"Literal": {"Value": "false"}}}` when hidden, removed when shown (an entry left empty goes) | shown |

The other `ExplorationSettings` keys each have a parameter (G63, 2026-12-01). Their meanings are
the schema's descriptions; the defaults of an absent key are *inferred* (no Desktop file was
compared), except `hideVisualContainerHeader`, which Desktop leaves out of PBIR when `false`
(`crates/layout-bb/src/read.rs`, `SETTING_DEFAULTS`):

| Parameter | `report.json` `settings` | Absent means | BIcraft's viewer |
|---|---|---|---|
| `hide_visual_header` | `hideVisualContainerHeader` (written either way) | shown | a reader's window draws no visual header (neither More options and Focus mode nor the drill icons); the right-click menu stays |
| `filter_pane_search` | `disableFilterPaneSearch: true` when off, removed when on | on (*inferred*) | the Filters pane has no search box, for the author and readers |
| `comments` | `isReportAnnotationsDisabled: true` when off, removed when on | on (*inferred*) | nothing (a service feature) |
| `modern_visual_header` | `useStylableVisualContainerHeader` | off (*inferred*; a new report writes `true`) | nothing |
| `enhanced_tooltips`, `scaled_tooltips` | `useEnhancedTooltips`, `useScaledTooltips` | off (*inferred*) | nothing |
| `filter_pane_hidden_in_edit_mode` | `filterPaneHiddenInEditMode` | off | nothing (the schema's description, "Hide the filter pane in view mode", does not match the key's name; not observed) |
| `pages_position` | `pagesPosition`: `PagesPane` or `Bottom`; `null`/`""` removes it | the service's choice | nothing |
| `automated_insights`, `default_aggregate_names`, `developer_mode`, `display_units_none` | `allowAutomatedInsightsNotification`, `useDefaultAggregateDisplayName`, `enableDeveloperMode`, `defaultDisplayUnitsToNone` | off (*inferred*) | nothing |
| `query_limit`, `custom_memory_limit`, `custom_timeout_limit` | `queryLimitOption` (`None`, `Shared`, `Premium`, `SQLServerAS`, `AzureAS`, `Custom`, `Auto`), `customMemoryLimit`, `customTimeoutLimit` (texts) | none | nothing (BIcraft's engine has its own limits) |
| `default_perspective`, `locale` | `defaultDataExplorePerspective`, `locale` (texts) | none | nothing |
| `field_parameter_skip_levels` | `fieldParameterReportSettings.skipHierarchyLevelPersistence` | off (*inferred*) | nothing |

What the viewer applies of the earlier settings: `persistent_filters` (off, nothing a reader leaves
in the report is kept for their next visit, on a server or on their own machine: page, slicers,
filters; what was kept before is not given back, and a server removes it; since 2026-12-31), the interaction defaults, `export_data`
(`visual.export_data` and the Export data dialog), `filter_pane_visible` and
`allow_change_filter_types` (a reader's Filters pane and `view.interact filter`). Not applied,
for want of the feature in BIcraft: `personalize_visuals` (no personalize pane) and `cross_report_drillthrough` (`view.interact
drillthrough` refuses cross-report pages).

Desktop's View › Filters only hides the pane while editing and is not saved (Learn); BIcraft's
pane toggles are window preferences. A legacy layout keeps the same keys in `config.settings` and
`config.objects` (`legacy-layout-bb.md` §2); the reader keeps `outspacePane` `visible`.

## Page view and page options (View tab)

Sources: Microsoft Learn, "Apply page size and settings in a Power BI report"
(`power-bi/create-reports/power-bi-report-display-settings`, dated 2026-08-31) and "Use
gridlines and snap-to-grid in Power BI reports" (`power-bi/create-reports/desktop-gridlines-snap-to-grid`,
dated 2026-02-17); the public page schema (`PageDisplayOption`, "Defines how the page is
scaled", vendored under `crates/pbir/schemas/page/`). No Desktop file was compared.

- **Page view** (Fit to page, the default; Fit to width; Actual size) is the page's
  `displayOption` (`FitToPage`, `FitToWidth`, `ActualSize`), written by
  `page.set_display_option`; a legacy layout keeps it as the section's numeric `displayOption`
  (1, 2, 3; `legacy-layout-bb.md` §3). The app's canvas scales the page by it.
- **Reading direction** (BIcraft's own, no Desktop setting): the annotation `BIcraft_Direction` of the page
  or visual, `rtl`, `ltr` or `auto`; without it, left to right ([right-to-left.md](../dev/right-to-left.md)). Power BI
  Desktop 2.161.851.0 (2026-12-23, a synthetic report of ours, PBIX and PBIP) keeps annotations at a save and
  leaves them out of a page or visual it copies; it keeps and copies an entry `{selector: {id}, properties: {}}` of an object
  it knows, so the direction is there too, as the id `BIcraft_Direction:rtl` in the page's
  `objects.pageInformation` or the visual's `visualContainerObjects.general`. The settings of Desktop's own that turn a
  visual are in [reading-direction.md](reading-direction.md).
- **Show gridlines**, **Snap to grid**, BIcraft's **Smart guides** switch and **Lock objects** ("Lock all objects on the canvas so
  that they can't be moved or resized") have no property in the published report, page or
  visual container schemas, so BIcraft keeps them as the author's window preferences, never in
  the file. Learn says gridlines and snapping operate independently.
- The status bar's zoom is a view setting of the window, not saved.
- Page thumbnails: none of these pages describes them; "Use Report view in Power BI Desktop"
  (`power-bi/create-reports/desktop-report-view`) shows the pages as tabs in the navigation area
  below the canvas, which the app's page tabs are.

## Opening page and landing page (`pages.json`)

Sources: the public pagesMetadata schemas 1.0.0 and 1.1.0 vendored under
`crates/pbir/schemas/pagesMetadata/` (property descriptions of `activePageName` and
`landingPageName`). No Desktop file was compared.

- `activePageName` is the page the report opens on, the one it was saved on
  (`page.set_active`, Open on this page); a legacy layout keeps it as `config.activeSectionIndex`.
- `landingPageName` (pagesMetadata 1.1.0; 1.0.0 has no such property and allows no other) is
  the page the report always opens on for every user, overriding `activePageName`; its value is
  the page name, not the display name. `page.set_landing` writes it (a page tab's Set as landing
  page) or removes it (`clear`); removing the page removes it too. A report read with a 1.0.0
  `$schema` is written with the writer's default, 1.1.0, once a landing page is set. A legacy
  layout has no known place for it, so `page.set_landing` refuses one.

## Filters pane formatting and card order

Sources: the public page schema 2.1.0 (`PageFormattingObjects`: `outspacePane` → `OutspacePane`,
`filterCard` → `FilterCard`; `https://developer.microsoft.com/json-schemas/fabric/item/report/definition/page/2.1.0/schema.json`,
vendored under `crates/pbir/schemas/page/2.1.0/`); the public report schema 3.3.0, whose
`outspacePane` holds only `expanded` and `visible` (the formatting is the page's); the public
report theme schema 2.157 (`visualStyles.page.*.outspacePane`, `filterCard` with `$id`
`Available` / `Applied`, the property titles; `crates/visuals/schemas/`); Microsoft Learn,
"Format filters in Power BI reports" (`power-bi/create-reports/power-bi-report-filter`, dated
2026-10-21: the pane is formatted per page from the Format pane with nothing selected, applied
and available cards separately, theme defaults under `visualStyles` › `*` › `*`). No file
Desktop saved was compared.

**Formatting** (`page.format_filter_pane {page, card: pane|available|applied, …}`,
`crates/engine/src/filter_pane_format.rs`). The pane's properties go to the `objects.outspacePane`
entry without a selector, a card state's to the `objects.filterCard` entry whose `selector` is
`{"id": "Available"}` or `{"id": "Applied"}` (written `properties` then `selector`; the id is
the theme's `$id`, *inferred* for a page entry). Values are PBIR literals: colours
`{solid: {color: '#RRGGBB'}}`, numbers `12D`, booleans, the font family as a quoted text.

| Parameter | Pane (`OutspacePane`) | Cards (`FilterCard`) | Learn / theme schema title |
|---|---|---|---|
| `background_color`, `transparency` (0–100) | `backgroundColor`, `transparency` | the same | Background colour, Transparency |
| `foreground_color` | `foregroundColor` | the same | Font and icon colour |
| `font_family` | `fontFamily` | the same | Font family |
| `border`, `border_color` | `border`, `borderColor` (the line between the report and the pane) | the same (a one-pixel line around each card) | Border, Border colour |
| `input_box_color` | `inputBoxColor` | the same | Input box colour |
| `title_size`, `header_size`, `search_text_size` (6–72) | `titleSize`, `headerSize`, `searchTextSize` | — | Title, Header, Search text size |
| `checkbox_color` | `checkboxAndApplyColor` | — | Checkbox and Apply colour |
| `width` (100–1000) | `width` | — | (page schema only) |
| `text_size` (6–72) | — | `textSize` | Text size |

`null` removes a property, `reset` the card's properties (an entry left empty goes, then an
empty `objects`). The snapshot's `filter_pane_format: {pane, available, applied}` resolves each
property from the theme (`visualStyles.*.*` then `visualStyles.page.*`, base then custom theme;
a `filterCard` entry without `$id` formats both states under the state's own) and then the page
(an entry without a selector, then the state's). A card is *applied* when it has a condition.
The ranges are BIcraft's. A legacy layout keeps the page's `objects` in its section `config`
(`legacy-layout-bb.md`).

**Card order** (`filter.order {level: report|page|visual, page?, visual?, sort?, field?, to?}`,
`crates/engine/src/filter_edit.rs`). Source: the public `filterConfiguration` schema 1.3.0
(`filterSortOrder`: `Ascending` and `Descending` by the field's display name, `Custom` by each
filter's `ordinal`, filters without one at the end, then by display name; vendored under
`crates/pbir/schemas/filterConfiguration/1.3.0/`) and Microsoft Learn's page above (the cards
are listed alphabetically by default and can be dragged within their level). An absent
`filterSortOrder` is therefore read as `Ascending` (*inferred* from Learn). `sort` writes
`filterSortOrder`; `field` with `to` moves that card to the `to`-th place of the shown order
(past the end: last) and writes `Custom` with `ordinal` 0…n−1 on every card of the level. The
display name is the card's `displayName`, else the column or measure name, compared without
case. Ordinals are kept when the order goes back to A to Z. The snapshot lists each level's
cards in this order with `filter_sort` (`ascending`, `descending`, `custom`). A legacy layout
stores `filterSortOrder` as the codes 1, 2, 3 (`legacy-layout-bb.md`) and keeps the ordinals.

## Include and Exclude

Sources: the public `filterConfiguration` schema 1.3.0 (`FilterContainer.type` lists `Include`
and `Exclude`; `howCreated` lists `Include`, "created by including a data point in a visual",
and `Exclude`; `field` is optional; vendored under `crates/pbir/schemas/filterConfiguration/1.3.0/`),
the semantic query schema's `In`, `Not` and `Or`, and black-box observation: Power BI Desktop
2.161.851.0 (Microsoft Store, French UI), 2026-12-18, Include and Exclude picked from a data
point's right-click menu on our synthetic report (one table, `Sales[Category]`,
`Sales[Product]`, a measure; a column chart by Category, one with Product in the legend, a table
and a matrix), the PBIX saved after each step and its `visual.json` read. The steps and the cards
Desktop saved are recorded in `crates/engine/tests/desktop/include_exclude.json`. A second
session the same day (same version) on a report of two related tables, with whole number,
decimal, date and true/false columns and group columns (the report of docs/formats/groups.md
"Group data", saved as a PBIP) is recorded in `crates/engine/tests/desktop/group_data.json`.

**The card.** Include and Exclude each add one visual-level filter card:

| Key | Include | Exclude |
|---|---|---|
| `name` | a new 20-hex-digit name, kept while the card is joined | the same |
| `type`, `howCreated` | `Include` | `Exclude` |
| `field` | none, also for a point of one column | none |
| `filter` | `Version` 2, one `From` entry per table (`{Name, Entity, Type: 0}`, aliased by its first letter: `s` for `Sales`), in the order of the `In`'s columns, one `Where` whose condition is an `In` over the point's grouping columns with one row of literals per point | the same `In` under a `Not` |

The point's columns are those of the data point right-clicked: a column chart's category
(`[Category]`), a column of a chart with a legend (axis then legend: `[Category, Product]`), a
table's row (its grouping columns, whichever cell of the row is right-clicked), a matrix's value
cell (row then column field), a matrix's row header (the row field only). Points selected with
Ctrl+click are the `In`'s rows, in the order they were selected. The literals are written as a
cross-filter's: `'text'`, `1L` (a whole number), `3.25D` (a decimal),
`datetime'2026-01-05T00:00:00'` (a date), `true` and `false` (all observed), `null`. A point of two
tables (Region on the axis, Category in the legend) gives `From: [s Sales, p Product]` and the `In`
over `s.Region` and `p.Category`; a matrix's value of `Product[Category]` by `Sales[Region]` gives
`[p, s]`. A point of a chart whose legend shows a group as a `GroupRef` (Group data's) lists the
group column as a plain `Column` among the `In`'s columns, with the group's name as its value
(`[Qty, Qty (groups)]`, `[1L, '1 & 3']`).

*Ctrl+click on a matrix* does not mix a row header with values: Ctrl+click on a value after a row
header (or on a row header after a value) selects that point alone, so Exclude then removes that
value only. BIcraft's Ctrl+click on a point of other columns than the selection's does the same
(`view.interact`, every visual).

**A visual has at most one card of each type.**

- *Exclude when an Exclude card is there* joins it, under the same name: when its condition is
  `Not(In)` over the same columns, the new points become further rows of that `In`; otherwise
  (a matrix row header after a cell, or a cell after a row header) the excluded condition becomes
  `Or(Left: <the excluded condition>, Right: In(<new points>))` under the one `Not`, and later
  exclusions keep extending that chain on the right, also when their columns are those of an
  earlier `In` of it (`Or(Or(Or(In₁, In₂), In₃), In₄)`).
- *Include when an Include card is there* keeps the same card and name and writes the new points
  as its `In`'s only rows (two points included, then one of them: the card holds that one).
  Desktop only draws the points already included, so this equals keeping, of the included
  points, those picked. An Include over other columns than the card's (a matrix's row header
  after a value) rewrites the card the same way: same name, its `From` and `In` those of the new
  point only (`Product` alone, `In` over Category), so the visual shows that row's every value.
- *The other type's card is kept*: Include after an Exclude adds an Include card after it, and
  Exclude after an Include joins (or adds) the Exclude card and leaves the Include card as it was.
  The visual keeps both, ANDed as every visual-level filter.

**The Filters pane** lists the card on the visual's level with a title of the type and the
number of points ("Excluded (2)", "Included (1)" in our words) and, below it, the points, each
written `value (column)` and a point of two columns `Toys (Category) + Gamma (Product)`, joined by
commas, in the order of the condition (left to right). Expanded, the card lists the same points,
one per line, as plain items: a click on one changes nothing, and the card has no filter type to
pick. Its buttons are Remove, Lock and Hide (no Clear). Desktop sorts it among the level's cards
by its title.

**BIcraft.** `visual.include` and `visual.exclude {page, visual, points? | point?}`
(`crates/engine/src/point_filter.rs`; a data point's right-click menu) write these cards: a new
card as in the table; an exclusion joined to the Exclude card, as further rows or an `Or` (at most
24 `In`s chained, the depth the preview reads); an inclusion rewriting the Include card's
condition. A card Desktop saved is read back as it is written. The snapshot lists an Include or
Exclude card with `kind: points`, `type: include | exclude` and `condition: {points: [[{field,
value}]]}` (`point_filter::card_points`); the viewer evaluates its condition as any other `In`,
`Not` and `Or` (`preview_filters.rs`). The Filters pane shows the card as Desktop does, read-only;
its Remove, Lock and Hide buttons run `visual.clear_filters {card}` and `visual.filter {card,
locked | hidden}` (`card` is a card's name: these cards have no field).

## Validation

`validate_documents` returns `Issue { path, pointer, message }`:

1. **Schema.** Each JSON document is validated against the vendored schema its `$schema` names:
   the exact version when vendored; a newer minor of a known major is validated against the
   newest vendored minor (Desktop opens it, ORA-j12; this is how the observed
   `visualContainer` 2.13.0 documents are checked); an unknown major, a wrong schema kind for the
   file, a missing `$schema`, invalid JSON or a BOM are issues.
2. **Consistency.** `version.json`, `report.json`, `pages.json` and at least one page exist;
   `pageOrder` entries exist and are unique (a page missing from it is fine: Desktop lists it
   last and adds it on save); `activePageName` exists; page
   names and visual names (per page) are unique; `parentGroupName` names a visual group on the
   same page; `mobile.json` has its `visual.json`; every `resourcePackages` item of a
   `RegisteredResources`/`SharedResources` package exists as `StaticResources/<package>/<path>`;
   `bookmarks.json` items exist and bookmark files have a `bookmarks.json`; no unknown files under
   `definition/`.

**What the writer produces is checked against the same schemas**, by
`crates/engine/tests/report/schemas_tests.rs`: every command that edits a report with every
parameter of its form, the bookmarks of every view, every formatting property of the catalogue,
the templates, and conversions from a legacy layout; in a project, `.pbip`, `definition.pbir`,
`definition.pbism` and `.platform` too (a sample in the gate, everything in the
nightly run, [checks.md](../dev/checks.md#the-long-runs)). On 2026-12-24 the 17,741 distinct JSON files of the whole run
(all but the templates') were read again with an independent validator, Python's `jsonschema`
4 (draft-07, MIT): no violation, as ours.

**Validator.** `crates/pbir/src/schema.rs` (draft-07) with its own pattern matcher
(`crates/pbir/src/regex.rs`). The same validator backs `bicraft_pbir::JsonSchema`, which the
engine uses for report themes against `crates/visuals/schemas/reportThemeSchema-2.157.json`.

- **Compiled once.** A schema is compiled into an arena of nodes: `$ref`s become node ids,
  properties a sorted table, patterns compiled programs; messages are built only when an issue is
  reported. Each vendored root file (with the files it references) is compiled on first use and
  cached for the life of the process (`OnceLock<Mutex<HashMap>>` keyed by the vendored path,
  which is the `$schema` URL minus its prefix); parsed files are cached too, so roots share them.
  Timings: `docs/history/benchmarks-log.md` hot spot 3 (G11).
- **Bounded.** Nesting depth 1,500 (also stops `$ref` cycles), a 2 M-step budget and at most 100
  issues per document, at most 2 M schema nodes; validation (including `JsonSchema::validate`)
  runs on a thread with a 64 MiB stack.
- **Patterns.** ECMA-262 subset, unanchored as JSON Schema requires: literals, `.`, classes with
  ranges and `\d \w \s` (and negations), `\b \B`, escapes (`\n \t \xHH \uHHHH`…), groups
  (capturing, `(?:)`, named), lookaheads `(?=)` `(?!)`, `|`, greedy and lazy `* + ? {n,m}`, `^ $`.
  Matching is a Pike VM (an NFA simulation): linear in the string, no backtracking, no recursion
  over the input. Programs are capped at 20,000 instructions, `{n,m}` at 1,000, group nesting at
  64. A pattern outside the subset (backreferences, lookbehind, `\p{…}`) does not compile and
  accepts every string; as a `patternProperties` key it covers every property name (no
  `additionalProperties` error) without applying its schema. No vendored pattern is in that case
  (a unit test checks it).

Keyword coverage. Counts are the files that use the keyword: 106 vendored PBIR files, plus the
report theme schema (1 file); all declare draft-07. Found by walking every schema position of every
vendored file.

| Keyword | PBIR files | Theme | Implemented |
|---|---:|:---:|---|
| `type` (name or list), `properties`, `required`, `additionalProperties`, `const` | 106 | yes | yes |
| `$ref` (local `#/…`, relative file, absolute PBIR URL; `~0 ~1` and `%XX` in fragments) | 103 | yes | yes; draft-07 rule: siblings of `$ref` are ignored |
| `definitions` | 103 | yes | through `$ref` (so is `$defs`) |
| `items` (one schema) | 94 | yes | yes; tuple form and `additionalItems` too |
| `anyOf` | 88 | yes | yes |
| `maxLength` / `minLength` | 51 / 10 | yes | yes (counted in characters) |
| `enum` | 38 | yes | yes |
| `oneOf` | 27 | yes | yes |
| `patternProperties` | 7 (`^[0-9]+$`) | yes (`.*`, `^.+$`, `^(?!\*$).+$`) | yes |
| `pattern` | 5 (2 version patterns) | yes (colour, `^[A-Za-z0-9]+$`, visual-state list) | yes, all 9 distinct patterns compile |
| `allOf`, `not`, `minimum`, `maximum` | 0 | yes | yes |
| `$id`, `$schema`, `title`, `description` (106 each), `default` (46), `$comment` (theme only) | 106 | yes | annotations, ignored (`$id` only appears on roots) |
| `if`/`then`/`else`, `propertyNames`, `uniqueItems`, `contains` (+ `minContains`/`maxContains`), `dependencies`, `dependentRequired`, `dependentSchemas`, `minProperties`/`maxProperties`, `minItems`/`maxItems`, `exclusiveMinimum`/`exclusiveMaximum` (number, or draft-04 boolean), `multipleOf`, `additionalItems`, boolean schemas | 0 | 0 | yes, with unit tests |
| `format` | 0 | 0 | annotation only (draft-07 makes assertion optional; avoids false errors) |
| nested `$id` base changes, `$anchor`, `$dynamicRef`, `unevaluated*` | 0 | 0 | no |

No false errors on Desktop-written files: `tests/real_data.rs` validates every PBIX/PBIT under
`$BICRAFT_TESTDATA` (any depth) and requires zero issues (28 packages with a PBIR report locally,
2026-10-14).

**Why not the `jsonschema` crate.** No dependency tree (that crate pulls regex engines, URL/IDNA
parsing and a reference resolver, and needs care to stay offline); it follows the crate's
never-crash rules above; and it gives stable JSON pointers and messages for CLI/MCP output.
Schemas are embedded with `include_str!`.

## Licenses of vendored schemas

`crates/pbir/schemas/` holds every `schema.json` / `schema-embedded.json` of
`fabric/item/report/definition/` (106 files, unmodified; `definitionStructure` omitted) from
Microsoft's `json-schemas` repository, commit `49f4a76cb7a75fee2669b7cc6ba12ca4332050f7`. That
repository is under the **MIT License** (Copyright (c) Microsoft Corporation); its text is in
`crates/pbir/schemas/LICENSE`, provenance in `crates/pbir/schemas/SOURCE.txt`. MIT is compatible
with BIcraft's MIT OR Apache-2.0 distribution as long as the notice is kept.

## Tests

- `crates/pbir/tests/fixtures/sales.Report`: a synthetic report we authored (2 pages, card,
  column chart with sort and visual filter, table, slicer in a visual group, image bound to a
  registered PNG we generated, line chart with a hierarchy-level field, hidden textbox, report and
  page filters, 2 bookmarks with a group, a report extension, a mobile layout, a custom theme).
  It validates with zero issues and reads → writes byte-identically.
- `tests/real_data.rs` (local only): every `*.pbix`/`*.pbit` at any depth under
  `$BICRAFT_TESTDATA` with PBIR parts validates with zero issues; every top-level `*.pbix`
  with PBIR parts, and the folder in `$BICRAFT_PBIR_DIR`: zero validation issues, every document equal as JSON
  and identical to the source re-indented (key order), resources byte-identical, a second
  read/write stable, `write_dir` into a scratch folder reads back equal.

## Model notes (for `crates/report`)

- There is no typed place for `bookmarks.json`, `reportExtensions.json`, `mobile.json` or
  unknown `definition/` files; they ride in `Report.resources`. A dedicated
  `Report.documents: Vec<Resource>` (non-StaticResources files) would make that explicit; a legacy
  layout writer must ignore `definition/…` resources.
- `Position` has no `extra`; unknown position keys are kept in `Visual.extra["position"]`.
- `Report.schemas` holds one URL per kind; per-object versions live in each object's `extra`.

## Desktop behaviour (settled 2026-10-14)

Checked with Power BI Desktop 2.158.1304.0 (Store) on PBIP projects BIcraft generated: each was
opened, saved with the Save button (driven through UI Automation) and the files compared before and
after.

| Question | Desktop |
|---|---|
| Page folder name different from the page's `name` | Opens; both pages shown in `pageOrder` order. Save keeps the folder name. The reader trusts `name`, the writer names folders after it. |
| A page missing from `pageOrder` | Opens with that page last; save adds it to `pageOrder`. Not a validation issue. |
| Empty `themeCollection` (`{}`) | Opens; saved unchanged. |
| U+2028/U+2029 and non-ASCII text | Desktop writes ` ` escaped and non-ASCII raw (UTF-8); it reads raw U+2028 (what serde_json writes) without trouble. |
| Line endings | Desktop saves every PBIR file with CRLF; we write LF (both read the same). |

## Report validation against Desktop

`report.validate` (`crates/engine/src/report_checks.rs`) checks filters, hierarchy references
and bookmarks beyond plain field references. Severities were calibrated on 2026-10-14 with Power
BI Desktop 2.158.1304.0 (Store) on PBIP projects BIcraft generated, each with deliberately
broken filters or bookmarks. Desktop was driven through UI Automation: the project was opened,
the accessibility tree of the window was read (each visual's container names its error, e.g.
"visual error: one or more fields have a problem"), and bookmarks were applied one by one in the
bookmarks pane's View mode. Each broken filter sat alone on its visual so one failure could not
hide another; report and page filters were tried in separate projects. The tables had no rows (the
project had never been refreshed), which does not change whether a query fails.

**Rule.** An error is what makes Desktop refuse the file or show an error in a visual. A warning
is what Desktop opens and runs without complaint, even if the result is not what the JSON seems to
say.

### Filters

Every `filterConfig.filters[]` container of the report, its pages and visuals, and every filter
state of a bookmark (`byName`, `byExpr`, `byType`, `byTransientState` at report, section and
visual level). `Passthrough` and unknown types are skipped (the latter are schema issues).

| Case | Desktop 2.158 | `report.validate` |
|---|---|---|
| `RelativeDate` / `RelativeTime` on a column that is not a date (text, whole number), or on a hierarchy level whose column is not a date | the visual shows "couldn't retrieve the data"; as a report filter it breaks every visual of every page (the filter card reads "is (All)") | error |
| `RelativeDate` / `RelativeTime` on a measure | the visual shows "couldn't retrieve the data" (tried 2026-10-15, visual level) | error |
| `Contains` / `StartsWith` / `EndsWith` on a column that is not text | the visual shows "something went wrong with one or more filters" | error |
| A literal of the wrong type for its column (`'abc'` on a whole number in `In`, `5L` on text in a comparison; `null` fits any type) | the visual shows "something went wrong with one or more filters" | error |
| `Categorical` with a range comparison (`>`) | no error; the condition is applied as written | warning |
| `TopN` with a plain `In` list (no `Table` subquery) | no error | warning |
| `Categorical` (also `Include`, `Exclude`, `Tuple`, `TopN`) on a measure, visual level | no error | warning |
| `Advanced` with relative dates (`Now`/`DateAdd`/`DateSpan`) | no error | warning |
| `RelativeDate` whose condition does not use `Now` | no error | warning |
| `Include` with a `Contains` condition | no error | warning |
| A measure filter on a page | shown in the filter pane ("Total is greater than 1"), no visual error | warning |
| `VisualTopN` | tried 2026-10-15: a `{"VisualTopN": {"ItemCount": 2}}` condition keeps two rows; a plain `In` list runs as that list, no error | accepted with a `VisualTopN` item count or an `In` over a subquery; warning otherwise |

**A filter, a sort or a rule on a measure the report keeps** (written since 2027-01-02) has the source of its bindings: `Schema`
beside `Entity` where the expression names its table, and `{"Name": "s", "Schema": "extension", "Entity": "Sales", "Type": 0}` in
the `From` of a filter, whose conditions name the alias. Both places are in the published
[`semanticQuery` schema](https://developer.microsoft.com/json-schemas/fabric/item/report/definition/semanticQuery/1.4.0/schema.json)
(`StandaloneSourceRefExpression`, `EntitySource`, which may leave it out for the default one). Where a filter reads the
model's table too (a top N of a column by such a measure), each has an alias. Not seen in a file that Desktop saved
([G1453](../gaps-open.md#g1453-a-filter-on-a-measure-of-the-report-what-desktop-writes-2027-01-01)).

Shape rules (warnings): `TopN` holds an `In` with `Table`; `RelativeDate`/`RelativeTime` use
`Now`, `DateAdd` or `DateSpan`; `Categorical`, `Include`, `Exclude`, `Tuple` hold value lists (no
text operators, range comparisons, relative dates or subqueries); `Advanced` holds no relative
dates or subqueries. A container without `filter` (an empty filter card) is not checked.

### Hierarchies and date variations

Every `Hierarchy`, `HierarchyLevel` and `PropertyVariationSource` expression in visuals (queries,
formatting), filters and bookmarks, with `From` aliases resolved:

- `Hierarchy` on a `SourceRef`: the table has a hierarchy of that name (TMSL `hierarchies`,
  case-insensitive);
- `Hierarchy` on a `PropertyVariationSource`: the hierarchy is on the table the variation points
  to (its relationship's other end, else its `defaultHierarchy` table);
- `HierarchyLevel`: the hierarchy has that level;
- `PropertyVariationSource`: the column has a variation of that `Name`.

A missing hierarchy or level in a visual's query: Desktop shows "one or more fields have a
problem" in the visual, so these are errors (warnings in bookmarks). Variations, tried in Power BI
Desktop 2.160.1151.0 (Store, 2026-12-01) on a PBIP BIcraft wrote, with a date table of its own
made a variation by hand in the TMDL (`showAsVariationsOnly` on the table and
`joinOnDateBehavior: datePartOnly` on the relationship: without them Desktop did not open the
project): a table visual bound to the variation's hierarchy level (`HierarchyLevel` over
`Hierarchy` over `PropertyVariationSource`) draws the years; with a variation `Name` the column
lacks, or a level its hierarchy lacks, the visual shows "one or more fields have a problem", as
`report.validate`'s errors say. The same three bound as a `Column` over the
`PropertyVariationSource` (an auto date/time level without its hierarchy) drew an empty visual
with no message, the resolved one too, so that form's verdicts (errors for a wrong name or column,
a warning for a resolved one, which says to bind the level again) are BIcraft's; BIcraft never writes that form. A missing table or
column is reported once, by the field check, not again as a hierarchy.

### Bookmarks

Checked: the active page (`activeSection`) exists; every `sections` key is a page; every
`visualContainers` key is a visual of that page and every `visualContainerGroups` key a group of
that page; a captured `singleVisual.visualType` matches the visual's type (unless `targetType` is
set); every `options.targetVisualNames` entry is a visual of the active page; filter states as
above; fields as before.

Desktop opened a project whose nine bookmarks were each broken in one way (missing active page,
state of a missing page, of a missing visual, a filter on a missing column, a missing target
visual, a wrong visual type, a filter on a missing hierarchy, a page filter on a missing table).
It listed all nine in the bookmarks pane and applied each with no error: a missing active page
leaves the current page shown; broken filters are ignored and the visuals still show their data.
Saving the unmodified project wrote nothing. So every bookmark finding is a **warning**.

**Drill states (G55, 2026-11-25; checked in Desktop 2026-12-01).** `bookmark.capture` /
`bookmark.update` write the reader's drill of a visual into its `visualContainers` entry, in the
bookmark schema's `VisualContainerState`: `singleVisual.activeProjections` (role → the active
fields, as `QueryExpressionContainer`s), `singleVisual.expansionStates` for a matrix whose rows
are expanded, and the drilled values as `filters.byExpr` entries (`{name, type: "Categorical",
expression, filter, howCreated: 2}`; 2 is the filter schema's third origin, `Drill`).
`bookmark.apply` and `view.interact {action: "bookmark"}` read them back into the view's drill (a
bookmark without them resets the visual's drill), within the Data option.

Power BI Desktop 2.160.1151.0 (2026-12-01), on our synthetic column chart (axis Category,
Product; drill mode on, a click on one category, then Bookmarks › Add and save):

| Where | What Desktop saved |
|---|---|
| `visual.json` | `"active": true` on **both** axis projections (the level drilled into stays active above the shown one) and a `filterConfig` filter `{name, field: <Category column>, type: "Categorical", filter: <In 'value'>, howCreated: "Drill"}` |
| bookmark `activeProjections` | both levels, top first (`{"Category": [<Category>, <Product>]}`) |
| bookmark `filters.byExpr` | the drill filter (`howCreated: 2`, with `expression` and `filter`), plus `howCreated: 0` entries without a filter for the visual's other fields (Product `Categorical`, the measure `Advanced`) |
| bookmark rest | `singleVisual.visualType` and `objects: {}`; `options: {targetVisualNames: [<visual>], preserveNewVisualVisibility: true}`; schema 2.2.0, `explorationState.version` 1.3; a top-level `objects.merge.outspacePane` `expanded false` |

Desktop draws the drilled chart as the shown level's members labelled with the value drilled
into under them (a two-level axis filtered to that value). BIcraft writes the same `active`
flags and `activeProjections` and reads them back as the drill (a `Drill` filter on an active
level above the last one makes that level drilled into, not expanded), so its evaluator shows
the same two-level rows. It does not write the `howCreated: 0` entries, `visualType` or
`outspacePane`; it still writes bookmark schema 2.1.0. Since 2026-12-18 it writes `options` and
`explorationState.version` as Desktop 2.161.851.0 did (`1.3` with a selection or drill, `1.0`
otherwise; [interaction-oracle.md](../dev/interaction-oracle.md#matrix-cells-scatter-points-bookmark-options)),
without `preserveNewVisualVisibility`, which schema 2.1.0 does not define. Desktop 2.161.851.0
wrote its bookmarks with schema 2.3.0, which Microsoft had not published on 2026-12-18 (the
json-schemas repository held bookmark schemas up to 2.1.0 on its `main` and `live` branches, and
the 2.2.0 and 2.3.0 schema URLs answered 404): BIcraft keeps writing 2.1.0, the newest bookmark
schema it vendors, and validates a 2.2.0 or 2.3.0 bookmark against 2.1.0 (a newer minor than the
vendored ones); it reads Desktop's 2.3.0 bookmarks (the G29 corpus).

**The drill mode** (drill down on click, the ↓ toggle) is not part of a bookmark: Desktop saved
nothing for it, and applying the bookmark left the mode as it was, whether on or off
(2.160.1151.0). BIcraft does the same since 2026-12-01; from 2026-11-27 it had written the mode
as a formatting object of its own (`singleVisual.objects.merge.bicraftDrill`), which older
bookmarks may still hold: it is kept as written and no longer applied.

**A chart without `active` flags.** On a hierarchy axis with no projection marked, Desktop
showed the top level only (three categories) before drilling, as it does for a matrix. So does BIcraft
since 2026-12-26 (`preview::drilled_out`), for the drill roles of each visual type; it drew every level before.

### The pages a bookmark holds

Source: Microsoft Learn, "Create report bookmarks in Power BI" (read 2026-12-24): a bookmark captures the
state of a report page, and applying it changes that page's visuals. `bookmark.capture` and
`bookmark.update` write one entry in `explorationState.sections`, the page the reader is on
(`activeSection`). Until 2026-12-24 BIcraft wrote every page, so that the bookmarks of a report grew with
bookmarks × pages; those are still read, each page they name restored. A slicer synced with one the
bookmark holds, on a page without a section, takes the same selection, as a click gives it. Not compared
with a bookmark Desktop saved in a report of several pages with synced slicers
([G594](../gaps-open.md#g594-a-report-of-a-hundred-pages-what-is-left-2026-12-24)).

### Bookmark display mode and sort

Sources: the public `bookmark` 2.1.0 schema (`crates/pbir/schemas/bookmark/2.1.0/schema.json`,
`VisualContainerState`, `SingleVisualConfigState`, `VisualContainerDisplayMode`) and Microsoft
Learn, "Add spotlights to Power BI reports" and "Change how a chart is sorted in a report"
(read 2026-11-19). No Desktop-saved bookmark of this shape was compared.

| What | Where | Values |
|---|---|---|
| Visibility, spotlight, focus | `sections[p].visualContainers[v].singleVisual.display.mode` | `hidden`, `spotlight` (the page's other visuals dimmed), `maximize` (focus mode), `elevation` (not written) |
| Show as a table in focus | `singleVisual.display.maximizedOptions.dataTable` | `normal` (what BIcraft writes for Show as a table), `accessible`; either is read as the table shown |
| A reader's sort | `singleVisual.orderBy` | semanticQuery `QuerySortClause`s `{Direction, Expression}`: `Direction` 1 ascending, 2 descending; `Expression` the field as in `query.sortDefinition` |

- `VisualContainerState` takes only `filters`, `singleVisual` and `highlight`
  (`additionalProperties: false`); BIcraft wrote `display` on the container before 2026-11-19 and
  still reads it there.
- Learn says a spotlight active when a bookmark is added is kept in it; a bookmark's sort is the
  personalized sort a reader saves with a bookmark. BIcraft applies `orderBy` with the data
  options (not under `suppressData`) and `display.mode` with the display options.

**Slicer selections in a bookmark** (2026-11-19, G55; sources: the `bookmark` 2.1.0 schema,
`crates/pbir/schemas/bookmark/2.1.0/schema.json`, definitions `VisualContainerState`,
`SingleVisualConfigState`, `DataViewObjectDefinitionUpdates`; Microsoft Learn "Create report
bookmarks in Power BI", which puts slicers under the Data option). A slicer's selection is a
formatting-object update of its container:

```json
"visualContainers": { "<slicer>": { "singleVisual": {
  "visualType": "slicer",
  "objects": { "merge": {
    "general": [ { "properties": { "filter": { "filter": { "Version": 2, "From": [ … ], "Where": [ … ] } } } } ],
    "data": [ { "properties": { "numericStart": { "expr": { "Literal": { "Value": "10D" } } } } } ] } } } } }
```

`merge.general[0].properties.filter` has the shape a slicer stores in its own `objects.general`
(`visual.json`); `merge.data` carries the range and relative-date properties a range slicer
shows (`numericStart`, `numericEnd`, `startDate`, `endDate`, `relativeRange`,
`relativeDuration`, `relativePeriod`, `relativeTimePeriod`), only those set. A slicer with nothing
selected is written as `"remove": [{"object": "general", "property": "filter"}]`; applying it
also clears the range properties, as Clear does. BIcraft writes and reads only these two objects;
other merged objects, `remove` entries for other properties, `highlight` and `expansionStates` are kept
verbatim and not applied (`orderBy` and `display.mode`: above). The exact shape Desktop writes for an empty slicer
(a `remove`, or no `objects` at all) is *inferred* from the schema, not observed: a container
without either is left alone when applied. The legacy layout (`config.bookmarks` in
`Report/Layout`) keeps `explorationState` verbatim ([legacy-layout-bb.md](legacy-layout-bb.md)),
so the same shape is read and written there.

## Matrix expansion and per-level subtotals

Power BI Desktop 2.158.1304.0 (Store), 2026-10-15: black-box observations of our own report
(`oracle-gen grids`): Desktop opened it, its matrices were expanded through the report view
(visual header "Expand all down one level", context menu "Expand > Selection") and formatted in
the format pane, then saved; the saved `visual.json` files were read. The same shapes, written by
`oracle-gen expand`, were then opened and captured (`oracles/render-oracle`).

| Action in Desktop | What it saves |
|---|---|
| Expand all down one level (rows Region, Category) | every projection of the role gets `"active": true`; `expansionStates: [{roles: ["Rows"], levels: [{queryRefs: ["Sales.Region"], isPinned: true}, {queryRefs: ["Sales.Category"], isCollapsed: true, isPinned: true}], root: {}}]` |
| Expand > Selection on member South | the level gets `isCollapsed: true` and `identityKeys: [<the Column expression>]`; `root: {children: [{identityValues: [{Literal: {Value: "'South'"}}], isToggled: true}]}` |
| The same on a column hierarchy | the same under `roles: ["Columns"]` |
| Row subtotals, "per row level" on, level Region, subtotal off | `subTotals: [{properties: {perRowLevel: true}}, {properties: {levelSubtotalEnabled: false}, selector: {metadata: "Sales.Region"}}]` |
| Per level Category, subtotal label "Sous-cat" | `{properties: {levelSubtotalLabel: 'Sous-cat'}, selector: {metadata: "Sales.Category"}}` |
| Column subtotals label "SousCol" (not per level) | `{properties: {columnSubtotalsLabel: 'SousCol'}}` |

What Desktop shows for them:

- The projections' `active` flags choose the displayed levels: none marked shows the top level
  only, even with `expansionStates` that open the others; all marked without `expansionStates`
  shows every level expanded; `[false, true]` shows the second level alone (drilled down).
- Within the active levels, a level without `isCollapsed` has all its members expanded; members
  listed under `root.children` with `isToggled` invert that (an expanded member of a collapsed
  level; a collapsed one of an open level); nested `children` address deeper members (each
  `identityValues` holds that level's value only).
- A per-level entry names the field a subtotal totals over: `Sales.Region` (the top row field)
  switched the grand total row off, `Sales.Category` the subtotals of the Region members. With
  the subtotal position at the top, a switched-off level leaves its member rows without values.
- `rowSubtotalsLabel` / `columnSubtotalsLabel` (not per level) rename every subtotal and the grand
  total ("SousCol" over each channel's subtotal and over the grand total column).
- A field on both the rows and the columns of one matrix makes Desktop fail the visual's query
  ("error retrieving the data").

BIcraft's preview reads all of this (`crates/engine/src/preview_matrix.rs`: `data.row_expansion`,
`column_expansion`, `row_level_totals`, `column_level_totals`; `format.table.row_subtotals_label`,
`column_subtotals_label`) and the renderer draws it (`docs/dev/render.md`, Known differences).

Writing (2026-11-20): the author's `visual.expand {page, visual, role?, path? | level? | all? |
step?, collapse?}` (`crates/engine/src/interact_expand.rs`) applies the reader's matrix steps of
`view.interact` to the report visual itself and writes the shapes above: `path` is Expand or
Collapse › Selection (a `root.children` entry with `isToggled`), `level` › Entire level
(`isCollapsed` on that level, toggled members below it dropped), `all` › All, and `step`
(`expand_all`, `next`, `up`) the header's Expand all down one level, Go to the next level and
Drill up (the projections' `active` flags). It is undoable and round-trips through PBIP and
PBIX. The app sends it for the `+`/`-` buttons and the right-click Expand / Collapse entries
while editing; a reader's clicks stay `view.interact`. Each level of up to eight is evaluated
with the measure in its own filter context (never a sum of its children). The preview lists the
levels' fields as `data.row_level_refs` / `column_level_refs`, which the Format pane's Row
subtotals and Column subtotals cards use for their per-level rows (Show subtotal, Subtotal
label: one `subTotals` entry per field, `selector.metadata` = its queryRef), as Microsoft
Learn's "Create a matrix visual in Power BI" describes the cards and the `subTotals` object of
the public visual-container schema lists the properties. Not checked against a file Desktop
saved after 2026-10-15: the writer reuses the 2.158 shapes of the table above.

## Open questions

1. How Desktop orders several pages that are all missing from `pageOrder` (the reader sorts them
   by name).

## Public and black-box evidence

The PBIR loader facts (UTF-8 without BOM, `$schema` major rule, required files, `definition.pbir`
version) rest on Microsoft Learn and Desktop runs; see
[packaging-verification.md](packaging-verification.md) (P-* and PK-ENC-PBIR facts). New rule from
Microsoft Learn's PBIR naming convention (P-NAME): page, visual and bookmark names and their
folders must be letters, digits, underscores or hyphens, because Desktop ignores the others. The
writer refuses such names and `validate_documents` reports them.
